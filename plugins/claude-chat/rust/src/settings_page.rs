//! The Claude chat page in Wings Settings: the mode a new chat starts in, the view mode chats show and which kinds of fold
//! Verbose opens, how big its text is, and what lies behind it. It is laid out as Wings' own Settings panes are: sections of
//! rows with the name and what it does on the left and the control at the end. Where the page is wide, a made-up chat
//! session stays in a pane on the left and shows the view options as they are set, with the choices on the right; where it
//! is narrow the session sits above them. A fold kind the session doesn't show has a small preview under its row.

use std::cell::{Cell, RefCell};

use serde_json::Value;
use wings_plugin::{host::AccountChoice, task::spawn, ui::{Entry, Node, card, chips as choose, entry, muted, row, rows_card, section, select, setting, setting_field, setting_toggle, stack, text, SETTING_COLUMN}};

use crate::{
    claude_version,
    folds::{KINDS, Kind},
    prefs,
    session::MODES,
    settings_preview::{self, limit, session},
    view_mode::{self, Mode},
};

/// How wide the session pane is, and how wide the page has to be for it to sit beside the choices. Under that it moves to
/// the top of the choices, as the pane isn't drawn then.
const SESSION_WIDTH: u32 = 400;
const SIDE_BY_SIDE: u32 = 720;
/// How wide the "Pause" and "Stop" labels of an account's limits are, so their menus line up.
const LABEL_COLUMN: u32 = 48;

thread_local! {
    /// Whether the page is narrower than `SIDE_BY_SIDE`, as the split beside the choices says.
    static NARROW: Cell<bool> = const { Cell::new(false) };
    /// Whether chats go on by themselves once a limit resets, once read.
    static CONTINUES: Cell<bool> = const { Cell::new(false) };
    /// The Claude Code accounts, as Wings lists them, once read. The page shows a row of limits for each when there are two
    /// or more.
    static PROJECTS: RefCell<Vec<Value>> = const { RefCell::new(Vec::new()) };
    static ACCOUNTS: RefCell<Vec<AccountChoice>> = const { RefCell::new(Vec::new()) };
}

/// What an account is called in a row: its name, or "Default account" for the default one, with the email when it has one.
fn account_label(account: &AccountChoice) -> String {
    let name = account.name.clone().unwrap_or_else(|| "Default account".to_owned());
    match &account.email {
        Some(email) => format!("{name} · {email}"),
        None => name,
    }
}

/// Picks `limit` for one account: "Same as above" for the shared share, or one of the shares.
fn account_share(account: &AccountChoice, limit: prefs::Limit, name: &str, shared: &str) -> Node {
    let mut options = vec![(String::new(), format!("Same as above ({shared})"))];
    options.push((prefs::OFF.to_owned(), "Off".to_owned()));
    options.extend(prefs::LIMIT_SHARES.iter().map(|(value, label)| ((*value).to_owned(), (*label).to_owned())));
    let own = prefs::own_share(&prefs::account_at().get(), account.name.as_deref(), limit).unwrap_or_default();
    let who = account.name.clone();
    let menu = select(&format!("{name} {}", if limit == prefs::Limit::Pause { "pause at" } else { "stop at" }), &options, &own, move |share| {
        prefs::set_own_share(who.as_deref(), limit, (!share.is_empty()).then(|| share.to_owned()));
    });
    // The menu takes what its line has left after the label, so "Same as above (100%)" is never cut.
    stack().prop("grow", true).child(menu)
}

/// Each of your projects, to pick when its chats' tools load where it differs from every chat's. A worktree follows the project
/// it is one of.
fn per_project(projects: &[Value]) -> Option<Node> {
    let own = prefs::project_tools().get();
    let rows: Vec<Node> = projects
        .iter()
        .filter(|project| project["parentId"].is_null())
        .filter_map(|project| {
            let (id, name) = (project["id"].as_str()?.to_owned(), project["name"].as_str()?);
            let mut options = vec![(String::new(), "Same as above".to_owned())];
            options.extend(prefs::TOOL_LOADS.iter().map(|(value, label)| ((*value).to_owned(), (*label).to_owned())));
            let picked = own.get(&id).cloned().unwrap_or_default();
            let key = format!("project-{id}");
            let menu = select(&format!("{name} tools"), &options, &picked, move |load| prefs::set_project_tools(&id, load));
            let title = text(name).prop("weight", "medium");
            Some(entry(Entry { lead: None, title, detail: None, trailing: Some(stack().prop("width", SETTING_COLUMN).child(menu)) }).key(key))
        })
        .collect();
    (!rows.is_empty()).then(|| together([about("Tools per project", "Where a project's chats differ from the choice above. Its worktrees follow it."), stack().children(rows)]))
}

/// What "Same as above" follows: the shared percent, or "off" when the shared checkbox is off.
fn shared_label(on: bool, share: &str) -> String {
    if on { format!("{share}%") } else { "off".to_owned() }
}

/// With two or more accounts, a row for each to pick its own pause and stop share, else the shared one above.
fn per_account(accounts: &[AccountChoice]) -> Option<Node> {
    if accounts.len() < 2 {
        return None;
    }
    let (pause, stop) = (shared_label(prefs::pause_near_limit().get(), &prefs::pause_at().get()), shared_label(prefs::stop_near_limit().get(), &prefs::stop_at().get()));
    let rows = accounts.iter().map(|account| {
        let name = account_label(account);
        // One line for each limit: the labels share a column of one width so the two menus start at the same place, and each
        // menu fills the rest of its line.
        let labelled = |label: &str, menu: Node| row().prop("gap", "s").prop("align", "center").child(stack().prop("width", LABEL_COLUMN).child(muted(label).prop("size", "small"))).child(menu);
        let controls = stack()
            .prop("gap", "s")
            .child(labelled("Pause", account_share(account, prefs::Limit::Pause, &name, &pause)))
            .child(labelled("Stop", account_share(account, prefs::Limit::Stop, &name, &stop)));
        entry(Entry { lead: None, title: text(&name).prop("weight", "medium"), detail: Some(controls), trailing: None }).key(format!("account-{}", account.name.as_deref().unwrap_or("default")))
    });
    Some(together([about("Per account", "Each account's own share, or off, where it differs from the ones above. Same as above follows them."), stack().children(rows)]))
}

/// A choice between a few, on the segmented track other Wings settings use.
fn chips(label: &str, options: &[(&str, &str)], value: &str, on_change: impl Fn(&str) + 'static) -> Node {
    choose(label, options, value, on_change).segmented()
}

/// A row of a name and what it does, for the choices drawn under it.
fn about(name: &str, detail: &str) -> Node {
    entry(Entry { lead: None, title: text(name).prop("weight", "medium"), detail: Some(muted(detail).prop("size", "small")), trailing: None })
}

/// A section: its rows in one card split by hairlines, as Wings' own Settings panes group theirs.
fn group(name: &str, rows: impl IntoIterator<Item = Node>) -> Node {
    section(name, None, [rows_card(rows)])
}

/// One row of a group made of a setting and what goes with it, like its preview.
fn together(parts: impl IntoIterator<Item = Node>) -> Node {
    stack().prop("gap", "m").children(parts)
}

/// What a choice does, in a card under its row, in the rows' inset.
fn preview(content: Node) -> Node {
    entry(Entry { lead: None, title: card().child(content), detail: None, trailing: None })
}

const STARTS_OPEN: &str = "What starts open";
const STARTS_OPEN_DETAIL: &str = "A ticked fold starts open, a cleared one starts shut, and a click on it flips it. Every row but the subagent reports applies in the Verbose view mode only: Normal keeps those shut. Subagent reports apply in every view mode.";
const REPORT_LABEL: &str = "Subagent reports";
const REPORT_DETAIL: &str = "A subagent's full report in the chat, under \"↩ Report from …\". Every view mode. Clear it to start each as its first line. This is not the summary under an \"… finished\" line.";

/// A fold kind's label and its one-line description: what it is, and when it applies.
fn kind_text(kind: Kind, label: &'static str) -> (&'static str, &'static str) {
    match kind {
        Kind::Steps => (label, "The line over a run of tool calls, like \"Ran 1 command · Read 1 file\". Open, it lists the calls. Verbose only."),
        Kind::Command => (label, "What a Bash command printed, under its call. Verbose only."),
        Kind::Read => (label, "The file a Read gave back, under its call. Text in Verbose only, pictures in every view."),
        Kind::Edit => (label, "An edit's diff, or the content of a written file, under its call. Verbose only."),
        Kind::Search => (label, "What a Grep or a Glob found, under its call. Verbose only."),
        Kind::Web => (label, "The page a fetch got, or what a web search found, under its call. Verbose only."),
        Kind::Subagent => (label, "A subagent call's result, under its call. Verbose only."),
        Kind::Other => (label, "What any other tool printed, like an MCP tool or a skill, under its call. Verbose only."),
        Kind::Thought => (label, "Claude's thinking, under \"Thought for 7s\". Verbose only: the Thinking view mode opens it whatever this says."),
        Kind::Summary => ("Summaries of finished agents and commands", "The short summary under an \"… finished\" line. Verbose only."),
        Kind::Note => ("Notes from Claude Code", "What Claude Code wrote in your name, like hook output or a saved memory, as a \"⚙\" line. Verbose only."),
    }
}

/// The mock session, as the view options are now.
fn session_now() -> Node {
    let mode = Mode::of(prefs::detailed().get(), prefs::thinking().get());
    session(mode, |kind| prefs::opens(kind).get(), !prefs::fold_reports().get(), prefs::scale_of(&prefs::text_size().get()), prefs::diff_split().get())
}

/// The session in a section of its own, as a pane beside the choices or over them.
fn session_section() -> Node {
    section("Session preview", Some("A chat with the view options as they are set."), [session_now()])
}

/// The settings pages Wings lists, as the manifest's `contributes.settings.pages` names them. Wings shows one at a time
/// and starts the module with `{ "page": id }`; a Wings that doesn't know pages starts it with no args, and then every
/// group shows in one column.
pub const PAGES: [&str; 4] = ["chats", "appearance", "limits", "claude"];

thread_local! {
    /// The page this frame shows, from its args, or none to show every group.
    static PAGE: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// The page Wings asked for: one of `PAGES`, else none.
fn asked(args: Option<&Value>) -> Option<String> {
    let id = args?.get("page")?.as_str()?;
    PAGES.contains(&id).then(|| id.to_owned())
}

/// The page: the session pane beside the choices, each scrolling on its own, or in a narrow page the session over them.
/// The session shows what the Output and Appearance choices do, so only the pages that hold them draw it.
fn view() -> Vec<Node> {
    let page = PAGE.with(|page| page.borrow().clone());
    view_of(page.as_deref())
}

fn view_of(page: Option<&str>) -> Vec<Node> {
    if !matches!(page, None | Some("appearance")) {
        return vec![choices(page)];
    }
    let narrow = NARROW.with(Cell::get);
    let (start, end) = if narrow { (Vec::new(), vec![session_section(), choices(page)]) } else { (vec![session_section()], vec![choices(page)]) };
    let split = Node::new("Split")
        .prop("defaultSize", SESSION_WIDTH)
        .prop("collapseBelow", SIDE_BY_SIDE)
        // Room each side of the divider, so the session's cards and the choices' don't touch it.
        .prop("gap", "l")
        .on("onNarrow", |payload| NARROW.with(|narrow| narrow.set(payload["narrow"].as_bool().unwrap_or(false))))
        .child(Node::new("Slot").prop("name", "start").children(start))
        .child(Node::new("Slot").prop("name", "end").children(end));
    vec![split]
}

/// The groups of a page, or of all of them, in the order the one long page had.
fn choices(page: Option<&str>) -> Node {
    let groups = match page {
        Some("chats") => vec![new_chats()],
        Some("appearance") => vec![output(), appearance()],
        Some("limits") => vec![plan_limit()],
        Some("claude") => vec![remote_control(), claude_ai(), claude_code()],
        _ => vec![new_chats(), output(), plan_limit(), remote_control(), claude_ai(), appearance(), claude_code()],
    };
    stack().prop("gap", "l").children(groups)
}

/// What a new chat starts with: its mode and tools, and the same per project.
fn new_chats() -> Node {
    let tools = prefs::tools().get();
        group(
            "New chats",
            [setting(
                "Permission mode",
                "The mode a chat starts in. The picker in a chat's message box still changes it for that chat.",
                chips("Permission mode", &MODES, &prefs::mode().get(), |mode| drop(prefs::mode().set(mode.to_owned()))),
            ), setting(
                "Tools",
                "When Claude gets its tools. At the start, it has every one with no search first, and each session starts with all their descriptions in its context, which can be tens of thousands of tokens. While they fit, it has them all at the start until they take a tenth of its context, and searches above that. As needed, it searches for the rarer ones. Applies to chats you start or open again.",
                chips("Tools", &prefs::TOOL_LOADS, &tools, |load| drop(prefs::tools().set(load.to_owned()))),
            ), together([
                setting_toggle(
                    "Claude's checklist",
                    "Claude can keep a checklist of a longer task, shown over the message box as it works through it. Newer models don't get it unless this is on. It takes about 3,000 tokens of context. Applies to chats you start or open again.",
                    prefs::checklist().get(),
                    |on| drop(prefs::checklist().set(on)),
                )
                .key("checklist"),
                preview(settings_preview::checklist(prefs::checklist().get())),
            ])]
            .into_iter()
            .chain(PROJECTS.with(|projects| per_project(&projects.borrow())))
            .collect::<Vec<_>>(),
        )
}

/// How much of a turn a chat shows, and which folds start open.
fn output() -> Node {
    let modes = [Mode::Normal, Mode::Thinking, Mode::Verbose].map(|mode| (mode.name(), mode.name()));
    let mode = Mode::of(prefs::detailed().get(), prefs::thinking().get());
    // Each fold kind is a tick with what it is, and under it the chat element it opens or shuts. The subagent report's tick
    // sits next to the summaries': ticked is open, as for every row, and is the opposite of what `fold_reports` keeps.
    let mut starts: Vec<Node> = Vec::new();
    for (kind, key, label) in KINDS {
        let (label, detail) = kind_text(kind, label);
        let open = prefs::opens(kind).get();
        let tick = setting_toggle(label, detail, open, move |on| drop(prefs::opens(kind).set(on))).key(key);
        // Every tick has its own example under it, though the session beside them shows some in Verbose: the example is
        // what the tick itself changes, in any view mode.
        starts.push(together([tick, preview(settings_preview::kind(kind, open))]));
        if kind == Kind::Summary {
            let open = !prefs::fold_reports().get();
            starts.push(together([
                setting_toggle(REPORT_LABEL, REPORT_DETAIL, open, |on| drop(prefs::fold_reports().set(!on))).key("fold-reports"),
                preview(settings_preview::report(open)),
            ]));
        }
    }
        group(
            "Output",
            [
                setting(
                        "View mode",
                        "How much of a turn a chat shows. The View mode button in a chat and Ctrl+O change the same setting.",
                        chips("View mode", &modes, mode.name(), |name| {
                            if let Some(mode) = [Mode::Normal, Mode::Thinking, Mode::Verbose].into_iter().find(|mode| mode.name() == name) {
                                view_mode::set(mode);
                            }
                        }),
                    ),
                about(STARTS_OPEN, STARTS_OPEN_DETAIL),
            ]
            .into_iter()
            .chain(starts)
            .collect::<Vec<_>>(),
        )
}

/// What happens near the plan's usage limits.
fn plan_limit() -> Node {
    let (pause_at, stop_at) = (prefs::pause_at().get(), prefs::stop_at().get());
        group(
            "Plan limit",
            [
                together([
                    setting_toggle(
                        "Continue when the limit resets",
                        "A chat a usage limit stopped goes on by itself once it resets, as its Continue button does. A chat's \u{2026} menu and the limit's card set one chat apart.",
                        CONTINUES.with(Cell::get),
                        set_continues,
                    )
                    .key("auto-continue"),
                    preview(settings_preview::continues(CONTINUES.with(Cell::get))),
                ]),
                together([
                    setting_toggle(
                        "Tell Claude to pause near the limit",
                        "When your plan's 5-hour or weekly usage passes the share you pick, Claude is told to pause and ask you before more work, in every Claude Code session in Wings. Past the limit, work is billed as extra usage.",
                        prefs::pause_near_limit().get(),
                        |on| drop(prefs::pause_near_limit().set(on)),
                    )
                    .key("pause-near-limit"),
                    setting("Pause at", "The share of the limit.", chips("Pause at", &prefs::LIMIT_SHARES, &pause_at, |share| drop(prefs::pause_at().set(share.to_owned())))),
                    preview(limit("Claude pauses and asks", prefs::percent(&pause_at), false)),
                ]),
                together([
                    setting_toggle(
                        "Stop the chat's turn near the limit",
                        "A chat can also stop Claude's turn itself, as its Stop button does, once at this share and once more when the limit is used up. Send a message to go on.",
                        prefs::stop_near_limit().get(),
                        |on| drop(prefs::stop_near_limit().set(on)),
                    )
                    .key("stop-near-limit"),
                    setting("Stop at", "The share of the limit.", chips("Stop at", &prefs::LIMIT_SHARES, &stop_at, |share| drop(prefs::stop_at().set(share.to_owned())))),
                    preview(limit("The chat stops Claude's turn", prefs::percent(&stop_at), true)),
                ]),
            ]
            .into_iter()
            .chain(ACCOUNTS.with(|accounts| per_account(&accounts.borrow())))
            .collect::<Vec<_>>(),
        )
}

/// Remote Control for new chats.
fn remote_control() -> Node {
        group(
            "Remote Control",
            [together([
                setting_toggle(
                    "Turn on Remote Control in every new chat",
                    "Each new chat turns on Remote Control as it starts, so you can follow and answer it on claude.ai or in the Claude app. The phone button at the top of the chat still turns it off for that chat.",
                    prefs::remote_on_start().get(),
                    |on| drop(prefs::remote_on_start().set(on)),
                )
                .key("remote-on-start"),
                preview(settings_preview::remote(prefs::remote_on_start().get())),
            ])],
        )
}

/// Each account's claude.ai: Sign in until the `artifact` view has seen it signed in, then Signed in with a button that opens
/// claude.ai, so its artifacts open signed in without waiting for a link to one.
fn claude_ai() -> Node {
    let accounts = ACCOUNTS.with(|accounts| accounts.borrow().clone());
    claude_ai_of(accounts, &prefs::claude_ai_signed_in().get())
}

fn claude_ai_of(accounts: Vec<AccountChoice>, signed_in: &prefs::SignedIn) -> Node {
    let about_row = about(
        "Artifacts",
        "Artifact links in a chat open in a tab beside it, signed in to claude.ai as the chat's account. Each account signs in once, and they stay signed in side by side.",
    );
    let rows = accounts.into_iter().map(|account| {
        let key = format!("claude-ai-{}", account.name.as_deref().unwrap_or("default"));
        let label = account_label(&account);
        let name = account.name.clone();
        let on = signed_in.get(&crate::artifact::account_key(account.name.as_deref())) == Some(&true);
        let trailing = if on {
            let button = wings_plugin::ui::button("Open claude.ai", "outline", false, move || crate::artifact::open_home(name.clone()))
                .size("sm")
                .aria_label(&format!("Open claude.ai as {label}"));
            row().prop("gap", "s").prop("align", "center").child(muted("Signed in")).child(button)
        } else {
            let button = wings_plugin::ui::button("Sign in", "outline", false, move || crate::artifact::sign_in(name.clone()))
                .size("sm")
                .aria_label(&format!("Sign in to claude.ai as {label}"));
            row().child(button)
        };
        entry(Entry { lead: None, title: text(&label).prop("weight", "medium"), detail: None, trailing: Some(trailing) }).key(key)
    });
    group("claude.ai", std::iter::once(about_row).chain(rows).collect::<Vec<_>>())
}

/// How the chat looks.
fn appearance() -> Node {
    let split = prefs::diff_split().get();
        group(
            "Appearance",
            [
                    setting(
                        "Chat width",
                        "How wide the conversation is: Reading is a comfortable line, Wide gives code and tables more room, and Full fills what the tab and the panels leave (the prompt rail needs a narrower column).",
                        chips("Chat width", &prefs::CHAT_WIDTHS, &prefs::chat_width().get(), |width| drop(prefs::chat_width().set(width.to_owned()))),
                    ),
                    setting(
                        "Usage in the top row",
                        "Show this chat's context use and the 5-hour and weekly limits as numbers beside the account ring.",
                        chips("Usage in the top row", &[("off", "Off"), ("on", "On")], if prefs::usage_in_ring().get() { "on" } else { "off" }, |shown| drop(prefs::usage_in_ring().set(shown == "on"))),
                    ),
                    setting(
                        "Project tabs rail",
                        "Show a thin rail down the chat's left edge with a button for each tab of the project, to switch to it, and a + for a new chat or terminal.",
                        chips("Project tabs rail", &[("off", "Off"), ("on", "On")], if prefs::tabs_rail().get() { "on" } else { "off" }, |shown| drop(prefs::tabs_rail().set(shown == "on"))),
                    ),
                    setting(
                        "Diff layout",
                        "How a chat shows the lines an edit changes.",
                        chips("Diff layout", &[("one", "One column"), ("split", "Side by side")], if split { "split" } else { "one" }, |layout| drop(prefs::diff_split().set(layout == "split"))),
                    ),
                    setting(
                        "Long lines in code",
                        "How a code block in a reply shows a line longer than it is wide, in every chat.",
                        chips("Long lines in code", &[("scroll", "Scroll"), ("wrap", "Wrap")], if prefs::wrap_code().get() { "wrap" } else { "scroll" }, |lines| drop(prefs::wrap_code().set(lines == "wrap"))),
                    ),
                    setting(
                        "Text size",
                        "The size of the text in the conversation, in every chat.",
                        chips("Text size", &prefs::TEXT_SIZES, &prefs::text_size().get(), |size| drop(prefs::text_size().set(size.to_owned()))),
                    ),
                setting_field(
                    "Background",
                    "What lies behind the conversation. The shaders are dim, move slowly while Wings is in front, and stand still when your Mac reduces motion. They need a newer Wings.",
                    background(),
                ),
            ],
        )
}

/// The Claude Code version every chat runs.
fn claude_code() -> Node {
        group(
            "Claude Code",
            [together([about("Version", "The version every chat runs, and whether a newer one is out. Update Claude Code runs `claude upgrade`."), preview_plain(claude_version::section())])],
        )
}

/// The background's choice: a menu.
fn background() -> Node {
    let options: Vec<(String, String)> =
        prefs::BACKGROUNDS.iter().map(|(value, label)| ((*value).to_owned(), (*label).to_owned())).collect();
    select("Background", &options, &prefs::background().get(), |kind| drop(prefs::background().set(kind.to_owned())))
}

/// A part of the page that isn't a preview, in the rows' inset.
fn preview_plain(content: Node) -> Node {
    entry(Entry { lead: None, title: content, detail: None, trailing: None })
}

// A test build holds the main frame's `start` too: only the page's module exports this one.
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    spawn(async {
        if let Ok(answer) = wings_plugin::host::auto_continue(None).await {
            CONTINUES.with(|on| on.set(crate::limit_wait::Choice::of(&answer).all));
        }
    });
    PAGE.with(|page| *page.borrow_mut() = asked(wings_plugin::host::view_args().as_ref()));
    claude_version::check();
    wings_plugin::host::on_projects(|projects| PROJECTS.with(|kept| *kept.borrow_mut() = projects.to_vec()));
    spawn(async {
        if let Ok(accounts) = wings_plugin::host::accounts().await {
            ACCOUNTS.with(|kept| *kept.borrow_mut() = accounts);
        }
    });
    wings_plugin::run(view);
}

/// Lets every chat go on by itself after a limit or not, which the host takes only right after the click this runs in.
fn set_continues(on: bool) {
    spawn(async move {
        if let Ok(answer) = wings_plugin::host::set_auto_continue(None, Some(on)).await {
            CONTINUES.with(|kept| kept.set(crate::limit_wait::Choice::of(&answer).all));
            wings_plugin::messages::tell(crate::limit_wait::CHOICE_CHANGED, &serde_json::Value::Null);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_session_sits_beside_the_choices_with_room_at_the_divider_and_over_them_when_narrow() {
        let slot = |page: &serde_json::Value, name: &str| page["children"].as_array().unwrap().iter().find(|slot| slot["props"]["name"] == name).unwrap().to_string();
        NARROW.with(|narrow| narrow.set(false));
        let wide = wings_plugin::ui::tree_json(view().remove(0));
        assert_eq!(wide["type"], "Split");
        assert_eq!(wide["props"]["gap"], "l", "the panes' cards keep off the divider");
        assert!(slot(&wide, "start").contains("Session preview") && !slot(&wide, "end").contains("Session preview"));
        NARROW.with(|narrow| narrow.set(true));
        let narrow = wings_plugin::ui::tree_json(view().remove(0));
        assert!(!slot(&narrow, "start").contains("Session preview") && slot(&narrow, "end").contains("Session preview"));
        NARROW.with(|narrow| narrow.set(false));
    }

    fn texts(page: Option<&str>) -> String {
        wings_plugin::ui::tree_json(stack().children(view_of(page))).to_string()
    }

    #[test]
    fn each_settings_page_shows_its_own_groups_and_no_args_shows_them_all() {
        let (chats, appearance, limits, claude) = (texts(Some("chats")), texts(Some("appearance")), texts(Some("limits")), texts(Some("claude")));
        assert!(chats.contains("\"New chats\"") && chats.contains("Permission mode") && chats.contains("Claude's checklist") && !chats.contains("Plan limit") && !chats.contains("Session preview"));
        assert!(appearance.contains("Session preview") && appearance.contains("\"Output\"") && appearance.contains("Chat width") && !appearance.contains("Permission mode"));
        assert!(limits.contains("Plan limit") && limits.contains("Pause at") && !limits.contains("Chat width"));
        assert!(claude.contains("\"Remote Control\"") && claude.contains("\"Claude Code\"") && !claude.contains("Pause at"));
        // Older Wings start the module with no args: everything is on the one page, as before.
        let all = texts(None);
        for part in ["New chats", "Session preview", "\"Output\"", "Plan limit", "\"Remote Control\"", "Chat width", "\"Claude Code\""] {
            assert!(all.contains(part), "{part}");
        }
    }

    /// Signing in to claude.ai waited for an artifact link: each account has a Sign in of its own on the Claude page.
    #[test]
    fn the_claude_page_has_a_claude_ai_sign_in_for_each_account() {
        let account = |name: Option<&str>, email: &str| AccountChoice { name: name.map(str::to_owned), email: Some(email.to_owned()), signed_in: true, current: false };
        ACCOUNTS.with(|kept| *kept.borrow_mut() = vec![account(None, "me@example.com"), account(Some("work"), "me@work.example")]);
        let claude = texts(Some("claude"));
        assert!(claude.contains("\"claude.ai\""), "{claude}");
        assert!(claude.contains("Sign in to claude.ai as Default account · me@example.com"), "{claude}");
        assert!(claude.contains("Sign in to claude.ai as work · me@work.example"), "{claude}");
        assert!(!texts(Some("chats")).contains("Sign in to claude.ai"));
        ACCOUNTS.with(|kept| kept.borrow_mut().clear());
    }

    /// An account the `artifact` view saw signed in has a Signed in label and Open claude.ai instead of Sign in.
    #[test]
    fn a_signed_in_account_opens_claude_ai_instead_of_signing_in() {
        let account = |name: Option<&str>, email: &str| AccountChoice { name: name.map(str::to_owned), email: Some(email.to_owned()), signed_in: true, current: false };
        let accounts = vec![account(None, "me@example.com"), account(Some("Work"), "me@work.example")];
        let shown = |signed_in: &prefs::SignedIn| wings_plugin::ui::tree_json(claude_ai_of(accounts.clone(), signed_in)).to_string();
        let none = shown(&prefs::SignedIn::new());
        assert!(none.contains("Sign in to claude.ai as Work"), "{none}");
        assert!(!none.contains("Signed in") && !none.contains("Open claude.ai"), "{none}");
        let one = shown(&[("work".to_owned(), true), ("default".to_owned(), false)].into());
        assert!(one.contains("Open claude.ai as Work · me@work.example") && one.contains("Signed in"), "{one}");
        assert!(!one.contains("Sign in to claude.ai as Work"), "{one}");
        assert!(one.contains("Sign in to claude.ai as Default account"), "an account seen signed out still signs in: {one}");
    }

    #[test]
    fn the_page_comes_from_the_args_and_an_unknown_one_shows_everything() {
        assert_eq!(asked(Some(&serde_json::json!({ "page": "limits" }))).as_deref(), Some("limits"));
        assert_eq!(asked(Some(&serde_json::json!({ "page": "nope" }))), None);
        assert_eq!(asked(Some(&serde_json::json!({}))), None);
        assert_eq!(asked(None), None);
    }

    /// The manifest lists the pages the module knows, in the order Settings shows them.
    #[test]
    fn the_manifest_lists_every_page_the_module_knows() {
        let manifest: Value = serde_json::from_str(include_str!("../../wings-plugin.json")).unwrap();
        let pages = &manifest["contributes"]["settings"]["pages"];
        let ids: Vec<&str> = pages.as_array().unwrap().iter().map(|page| page["id"].as_str().unwrap()).collect();
        assert_eq!(ids, PAGES);
    }

    #[test]
    fn a_choice_sits_on_a_track_and_a_setting_has_its_name_and_detail_before_its_control() {
        let tree = wings_plugin::ui::tree_json(chips("Mode", &[("a", "A")], "a", |_| {}));
        assert_eq!(tree["props"]["segmented"], true);
        let tree = wings_plugin::ui::tree_json(setting("Mode", "What it does", text("control")));
        assert_eq!(tree["type"], "ListRow");
        let slots: Vec<&str> = tree["children"].as_array().unwrap().iter().map(|slot| slot["props"]["name"].as_str().unwrap()).collect();
        assert_eq!(slots, ["title", "detail", "trailing"]);
    }

    #[test]
    fn each_fold_tick_says_what_it_is_and_previews_the_element_it_opens_or_shuts() {
        use crate::settings_preview;
        let json = |node| wings_plugin::ui::tree_json(node).to_string();
        // A kind's preview holds its fold's body only when ticked.
        let samples = [
            (Kind::Steps, "cargo test parser"),
            (Kind::Command, "test result: FAILED"),
            (Kind::Read, "fn parse"),
            (Kind::Edit, "trim_end()"),
            (Kind::Search, "src/lexer.rs:9"),
            (Kind::Web, "The parser guide"),
            (Kind::Subagent, "Two checks skip"),
            (Kind::Other, "Reviewed 3 files"),
            (Kind::Thought, "expects the trailing newline"),
            (Kind::Summary, "two cases skipped"),
            (Kind::Note, "formatted 2 files"),
        ];
        assert_eq!(samples.len(), KINDS.len());
        for (kind, body) in samples {
            let (open, shut) = (json(settings_preview::kind(kind, true)), json(settings_preview::kind(kind, false)));
            assert!(open.contains(body) && !shut.contains(body), "{kind:?}: {open} / {shut}");
        }
        assert!(json(settings_preview::kind(Kind::Summary, true)).contains("Audit the discount code\\\" finished"));
        // A report shows whole when open and as its first line when shut.
        let (open, shut) = (json(settings_preview::report(true)), json(settings_preview::report(false)));
        assert!(open.contains("Both are fixed") && !shut.contains("Both are fixed") && shut.contains("Two checks skip the expiry date."));
        // The page has a labelled row and a description for each, the report's next to the summaries'.
        let page = json(stack().children(view()));
        for (kind, _, label) in KINDS {
            let (label, detail) = kind_text(kind, label);
            assert!(page.contains(label) && detail.ends_with('.') && page.contains(&detail.replace('"', "\\\"")), "{label}");
        }
        let (summary, report) = (page.find("Summaries of finished agents and commands").unwrap(), page.find("\"Subagent reports\"").unwrap());
        assert!(summary < report && report < page.find("Notes from Claude Code").unwrap());
        assert!(page.contains("What starts open") && page.contains("Every view mode"));
    }

    /// Every tick on the page has an example card in its own row, showing what it changes.
    #[test]
    fn every_checkbox_has_an_example_of_what_it_changes() {
        fn count(node: &serde_json::Value, kind: &str, out: &mut usize) {
            if node["type"] == kind && node["props"]["variant"] != "rows" {
                *out += 1;
            }
            for child in node["children"].as_array().into_iter().flatten() {
                count(child, kind, out);
            }
        }
        fn rows<'a>(node: &'a serde_json::Value, out: &mut Vec<&'a serde_json::Value>) {
            if node["type"] == "Card" && node["props"]["variant"] == "rows" {
                out.extend(node["children"].as_array().into_iter().flatten());
                return;
            }
            for child in node["children"].as_array().into_iter().flatten() {
                rows(child, out);
            }
        }
        let page = wings_plugin::ui::tree_json(stack().children(view()));
        let mut all = Vec::new();
        rows(&page, &mut all);
        let mut ticks_seen = 0;
        for row in all {
            let (mut ticks, mut examples) = (0, 0);
            count(row, "Checkbox", &mut ticks);
            count(row, "Card", &mut examples);
            ticks_seen += ticks;
            assert!(examples >= ticks, "a tick without its example: {row}");
        }
        // The fold kinds, subagent reports, continue, pause, stop, Remote Control and the checklist.
        assert_eq!(ticks_seen, KINDS.len() + 6);
        // Remote Control's example shows the lit (secondary) icon button only when it starts on.
        let json = |on| wings_plugin::ui::tree_json(settings_preview::remote(on)).to_string();
        assert!(json(true).contains("\"secondary\"") && !json(false).contains("\"secondary\""));
    }

    #[test]
    fn the_report_tick_is_open_when_ticked_and_keeps_the_fold_setting_as_it_was() {
        // Folding is off by default, so the tick starts ticked.
        assert!(!prefs::fold_reports().get());
        let page = wings_plugin::ui::tree_json(stack().children(view()));
        fn tick(node: &serde_json::Value) -> Option<bool> {
            if node["type"] == "Checkbox" && node.to_string().contains("Subagent reports") {
                return node["props"]["checked"].as_bool();
            }
            node["children"].as_array()?.iter().find_map(tick)
        }
        assert_eq!(tick(&page), Some(true));
    }

    #[test]
    fn booleans_are_switches_and_the_background_menu_sits_in_the_shared_control_column() {
        fn walk<'a>(node: &'a serde_json::Value, found: &mut Vec<&'a serde_json::Value>, kind: &str) {
            if node["type"] == kind {
                found.push(node);
            }
            for child in node["children"].as_array().into_iter().flatten() {
                walk(child, found, kind);
            }
        }
        let page = wings_plugin::ui::tree_json(stack().children(view()));
        let mut boxes = Vec::new();
        walk(&page, &mut boxes, "Checkbox");
        assert_eq!(boxes.len(), KINDS.len() + 6);
        assert!(boxes.iter().all(|b| b["props"]["switch"] == true), "every boolean is a switch");
        let mut columns = Vec::new();
        walk(&page, &mut columns, "Stack");
        let menu = columns.iter().find(|c| c.to_string().contains("\"Background\"") && c["children"][0]["type"] == "Select");
        assert_eq!(menu.map(|c| c["props"]["width"].clone()), Some(serde_json::json!(SETTING_COLUMN)));
    }

    #[test]
    fn appearance_has_the_project_tabs_rail_off_and_turning_it_on_keeps_it() {
        let page = wings_plugin::ui::tree_json(stack().children(view_of(Some("appearance"))));
        fn chips_named<'a>(node: &'a serde_json::Value, label: &str) -> Option<&'a serde_json::Value> {
            if node["type"] == "Chips" && node["props"]["label"] == label {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(|child| chips_named(child, label))
        }
        let (tree, handlers) = wings_plugin::ui::export(view_of(Some("appearance")));
        let chips = chips_named(&tree[0], "Project tabs rail").unwrap_or_else(|| panic!("the row: {page}"));
        assert_eq!(chips["props"]["value"], "off");
        assert!(page.to_string().contains("a + for a new chat or terminal"));
        let heard = std::rc::Rc::new(Cell::new(None));
        let kept = heard.clone();
        prefs::tabs_rail().on_change(move |on| kept.set(Some(*on)));
        assert!(handlers.call(chips["props"]["onChange"].as_str().unwrap(), &serde_json::json!({ "value": "on" })));
        assert_eq!(heard.get(), Some(true), "the choice writes the setting");
    }

    #[test]
    fn each_account_gets_a_row_of_limits_only_with_two_or_more() {
        let account = |name: Option<&str>| AccountChoice { name: name.map(str::to_owned), email: None, signed_in: true, current: false };
        assert!(per_account(&[account(None)]).is_none());
        let rows = wings_plugin::ui::tree_json(per_account(&[account(None), account(Some("work"))]).unwrap()).to_string();
        assert!(rows.contains("Default account pause at") && rows.contains("work stop at"), "{rows}");
        // Pause is on by default and stop is off, and "Same as above" says what each follows.
        assert!(rows.contains("Same as above (90%)") && rows.contains("Same as above (off)"), "{rows}");
        assert!(rows.contains("\"Off\""), "{rows}");
        // Each label sits in one row with its menu, which fills the rest of the line.
        fn pairs(node: &serde_json::Value, out: &mut Vec<String>) {
            let children = node["children"].as_array().cloned().unwrap_or_default();
            if node["type"] == "Row" && children.len() == 2 && children[1]["type"] == "Stack" && children[1]["props"]["grow"] == true && children[1].to_string().contains("\"Select\"") {
                out.push(children[0].to_string());
            }
            for child in &children {
                pairs(child, out);
            }
        }
        let mut labels = Vec::new();
        pairs(&wings_plugin::ui::tree_json(per_account(&[account(None), account(Some("work"))]).unwrap()), &mut labels);
        assert_eq!(labels.iter().filter(|label| label.contains("Pause")).count(), 2, "{labels:?}");
        assert_eq!(labels.iter().filter(|label| label.contains("Stop")).count(), 2, "{labels:?}");
        // The labels share one column width, so the menus start at the same place.
        let page = wings_plugin::ui::tree_json(per_account(&[account(None), account(Some("work"))]).unwrap()).to_string();
        assert_eq!(page.matches(&format!("\"width\":{LABEL_COLUMN}")).count(), 4, "{page}");
    }

    #[test]
    fn the_background_is_a_choice_of_the_plain_ground_or_a_shader_and_starts_on_ember_haze() {
        fn select_named<'a>(node: &'a serde_json::Value, label: &str) -> Option<&'a serde_json::Value> {
            if node["type"] == "Select" && node["props"]["label"] == label {
                return Some(node);
            }
            node["children"].as_array()?.iter().find_map(|child| select_named(child, label))
        }
        let page = wings_plugin::ui::tree_json(view().remove(0));
        let select = select_named(&page, "Background").expect("the background's choice");
        assert_eq!(select["props"]["value"], "gradient:ember");
        let options = select["props"]["options"].as_array().unwrap();
        let labels: Vec<&str> = options.iter().map(|option| option["label"].as_str().unwrap()).collect();
        assert_eq!(
            labels,
            [
                "Plain", "Ember haze", "Ink current", "Contour drift", "Dither dusk", "Sunrise", "Low mist", "Marble", "Terraces",
                "Ember pixels"
            ]
        );
        assert_eq!(options[1]["value"], "gradient:ember");
        assert_eq!(options[4]["value"], "gradient:dither");
        assert_eq!(options[9]["value"], "gradient:ember-pixels");
    }
}

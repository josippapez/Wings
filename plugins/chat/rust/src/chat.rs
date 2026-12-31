//! The chat page: it runs Claude Code headless in the tab's folder (`claude -p` with stream-json both ways and its
//! permission prompts sent here), shows the session as it goes, and sends what you type. Opened with `{ resume, cwd,
//! program }` it continues a session that ran in a terminal. The tab keeps the session's id, so after Wings restarts it
//! continues that session again. Past sessions of the project open in the same tab, and so does a new chat.
//!
//! Everything the chat writes to Claude Code is your doing (a message, an answer, a pick, Stop); what it asks as Claude
//! Code starts goes with the start. The Claude Code plugin writes it without a click of its own (`link.rs`).

use std::{cell::RefCell, collections::{HashMap, HashSet}};

use serde_json::{Value, json};
use wings_plugin::{
    diff,
    format::{basename, truncate},
    git,
    host,
    messages,
    session_provider::Effect,
    task,
};

use crate::{
    images,
    commands,
    fork::{self, Launch},
    fork_view, issues,
    mentions::{self, Files},
    plugins, prefs,
    composer::{self, Escape},
    session::{self, SlashCommand, Draft, Heard, Item, Outgoing, Provider, Restore, Row, Session, WriteId, lines},
    usage::Panel,
};

/// How many of the newest items the chat shows at first, and how many more each scroll up to the top adds.
pub const PAGE: usize = 80;
/// How many entries of a resumed session's transcript are read back.
/// How many entries of a session read back the chat asks for, and how much of each string of them: a whole long session,
/// with as much of each output as the conversation keeps.
pub(crate) const HISTORY_ALL: u32 = crate::session::HISTORY_ALL;
pub(crate) const HISTORY_CUT: u32 = crate::session::OUTPUT_KEPT as u32;
/// What a session read back is made of: your messages (those sent while Claude worked are attachments), Claude's, where a
/// rewind cut it, its name, and what your slash commands printed (`system`).
pub(crate) const HISTORY_KINDS: [&str; 7] = ["user", "assistant", "system", "last-prompt", "attachment:queued_command", "ai-title", "custom-title"];

#[derive(Debug, PartialEq)]
pub enum State {
    Starting,
    Running,
    /// Claude Code ended, as it does when its input closes.
    Ended,
    /// It couldn't start, or stopped on an error: why.
    Failed(String),
}

pub struct Chat {
    pub session: Session,
    /// The message being typed.
    pub draft: String,
    /// Whether Tab on a bare mid-message `/` asked for every command.
    slash_all: bool,
    /// When the slash menu last asked Claude Code to look for skills again (`menu_reload.rs`).
    menu_reload: crate::menu_reload::MenuReload,
    /// The pictures pasted into the message, as (media type, base64), sent with it.
    pub images: Vec<(String, String)>,
    /// Why the last picture pasted or picked couldn't be added, shown in the message box until a picture is added or the
    /// message sent.
    pub image_note: Option<String>,
    /// How many items are shown, back from where they end.
    pub shown: usize,
    /// Where the items shown end while you read an older part of a session too long to show whole, none at the newest.
    pub until: Option<usize>,
    /// The conversation is scrolled away from its end, as the page's `Scroll` last said (`onFollow`).
    pub scrolled_up: bool,
    /// The pull requests and issues the conversation names, for the side panel.
    pub refs: crate::refs::Refs,
    /// The name of the folder Claude Code runs in.
    pub folder: String,
    pub state: State,
    /// Your setting for how tool calls show: Compact folds them, Detailed opens every run and each call's output.
    pub detailed: bool,
    /// Your setting for showing what Claude thought open, in the Thinking view mode (`view_mode.rs`).
    pub show_thinking: bool,
    /// The search over the conversation (`search.rs`).
    pub search: crate::search::Search,
    /// The messages you bookmarked in this session (`bookmarks.rs`).
    pub bookmarks: crate::bookmarks::Bookmarks,
    /// Your settings for which kinds of fold Detailed starts open (`folds.rs`).
    pub opens: crate::folds::Opens,
    /// Your setting for subagent reports starting folded (`prefs::fold_reports`).
    pub fold_reports: bool,
    /// Your setting for the conversation's text size, as the `textScale` its scroll takes.
    pub text_scale: f32,
    /// The usage or context dialog, over the chat while it is open, and whether the usage dialog lists the last week's
    /// contributors in place of the last day's.
    pub panel: Option<Panel>,
    pub panel_week: bool,
    /// The plugins dialog, over the chat while it is open.
    pub plugins: Option<plugins::Dialog>,
    /// The picture shown large in a dialog, by id.
    pub picture: Option<String>,
    /// The groups of tool calls you clicked, by their first row's key (`Chat::step_key`): each flips what `detailed` shows.
    pub open_steps: HashSet<String>,
    /// The tool calls whose output you clicked, by their id: each flips what `detailed` shows.
    pub open_outputs: HashSet<String>,
    /// The project's files, for @-mentions.
    pub files: Files,
    /// The Wings and GitHub issues for #-references.
    pub issues: crate::issues::Issues,
    /// What you have picked and typed on the cards that wait for an answer, by request.
    pub drafts: HashMap<String, Draft>,
    /// You folded the checklist while Claude worked on it.
    pub todos_folded: bool,
    /// You opened the checklist while no turn was at work on it: what it last changed after, so it folds again once it changes.
    pub todos_opened: Option<String>,
    /// What Claude is doing, for the status line, and since when (ms).
    pub doing: (String, u64),
    /// The background task whose output is open in a dialog, by its id.
    pub task: Option<String>,
    /// The folders you added with /add-dir, which Claude Code is let into each time it starts here, and the tab keeps.
    pub dirs: Vec<String>,
    /// The project's home this chat coordinates (its folder, the id Wings lists it by), whose repos Claude Code is let into
    /// each time it starts here (`coordinator.rs`). They stay apart from `dirs`, which are the folders you added.
    pub home: Option<String>,
    /// Which of the home's project chats this is (`threads::FIRST` for the one Wings opens with the home): the threads it
    /// starts are its own.
    pub project_chat: String,
    pub home_dirs: Vec<String>,
    /// The home's repos when they changed, waiting for the turn that runs to end.
    pub home_next: Option<Vec<String>>,
    /// The thread this chat is, as (its id, its home): started by a coordinator in one repo's worktree (`thread_mail.rs`).
    pub thread: Option<(String, String)>,
    /// This thread's project chat stopped its Claude Code (`thread_mail::stop`): a message starts it again on its session.
    pub thread_stopped: bool,
    /// The model and effort the project starts this new thread or project chat on (`threads::models_key`), over its account's.
    pub project_choice: std::collections::BTreeMap<String, String>,
    /// The name a project's chat or thread has on claude.ai and in the Claude app, under the project's name, which Remote
    /// Control turns on with (`project_names`).
    pub remote_name: Option<String>,
    /// The agent Claude Code runs as (`--agent`), which the tab keeps and a restart is needed to change.
    pub agent_type: Option<String>,
    /// The message the Fork from here dialog is about, by its uuid.
    pub fork_from: Option<String>,
    /// The header's Fork is asking before it forks.
    pub fork_ask: bool,
    /// The model and effort dialog of `/model` is open (`screens.rs`).
    pub model_dialog: bool,
    /// The `/help` dialog, while it is open, with what its search field holds (`help_view.rs`).
    pub help: Option<String>,
    /// Where this chat was forked from, as the note at its top says: the name of the original session.
    pub forked_from: Option<String>,
    /// Whether the tab is narrower than the side panel and the conversation need side by side, as the page's split says: None
    /// until it has measured. Then the panel floats over the conversation, and Escape or a press outside puts it away.
    pub narrow: Option<bool>,
    /// Whether the page is narrower than the header needs with the plugins' status as an icon, then with the branch as one
    /// too (`view::head_at`), as the page's splits say: None until they have measured. Between them the header drops its
    /// least needed words first, and only below both does the strip keep to icons.
    pub head_narrow: [Option<bool>; 2],
    /// Whether the page has room for the pane, the conversation and the place card side by side, as the page's split says
    /// (`ring::floating`).
    pub card_fits: bool,
    /// Your choice for every chat of showing diffs side by side (`prefs::diff_split`). A narrow tab keeps one column.
    pub diff_split: bool,
    /// Your choice for every chat of wrapping a reply's long code lines (`prefs::wrap_code`).
    pub wrap_code: bool,
    /// The place card's groups you folded, by key (`prefs::panel_closed`), for every chat. All open until you fold one.
    pub panel_closed: Vec<String>,
    /// Your choice for every chat of what lies behind the conversation (`prefs::background`): the page's `backdrop`, the
    /// shader Wings draws, else none for the plain ground.
    pub backdrop: Option<String>,
    /// The pane docked beside the conversation, if one is open (`pane.rs`): one at a time.
    pub pane: Option<crate::pane::Pane>,
    /// How wide the pane is, as the widen button or its dragged edge last set it (`pane::width_of`).
    pub pane_width: Option<u32>,
    /// The same for a browser tab in the pane, which starts as wide as the page lets it (`pane::FULL`).
    pub tab_width: Option<u32>,
    /// Whether the page is too narrow for the pane beside the conversation, as the pane's split says: None until it has
    /// measured. Then the pane takes the page's place.
    pub pane_narrow: Option<bool>,
    /// The tabs other plugins opened for this chat, as Wings lists them (`browsing::heard`).
    pub opened: Vec<crate::browsing::Opened>,
    /// The tabs of other projects linked to this chat: its threads' chats, by their Claude session (`browsing::heard`). The Threads
    /// pane draws one of them, never the dock.
    pub linked: Vec<crate::browsing::Linked>,
    /// This page is drawn in another chat's pane (`host::on_placed` "pane"), whose head already names it.
    pub in_pane: bool,
    /// The call of the blocked one the foot's prompt shows, when you stepped to an older one: None, or one that no longer
    /// waits, shows the newest (`blocked::foot`).
    pub blocked_shown: Option<String>,
    /// Whether the account and limits popover under the header's ring is open (`ring.rs`).
    pub usage_open: bool,
    /// Your choice for every chat of how wide the conversation's column is (`prefs::chat_width`): `view::Width`.
    pub chat_width: String,
    /// Whether the header's ring shows the usage numbers beside it (`prefs::usage_in_ring`).
    pub usage_in_ring: bool,
    /// The tabs of the project that holds this chat, as Wings last listed them (`project_tabs`): none on a Wings that
    /// doesn't list them.
    pub project_tabs: Vec<crate::project_tabs::ProjectTab>,
    /// The background agent a message is being written to, by its id, and the message.
    pub message_to: Option<(String, String)>,
    /// The viewers this chat opened for a review of what Claude changed, by id: their comments are this chat's.
    pub reviewing: Vec<String>,
    /// A count of the branch runs, and the one asked for while it did, which runs after it.
    counting: bool,
    count_next: Option<(u32, String)>,
    pub branch: Option<String>,
    /// Which of the session's edits git shows as not committed yet. None outside a repo and until git answers: then all count.
    pub uncommitted: Option<crate::uncommitted::Uncommitted>,
    /// The project's terminal tabs lent to this chat (`dock.rs`): those picked from the title's menu or the rail, and those
    /// Claude opened with Wings' `open_pane`, which Wings lends it from the start.
    pub lent: Vec<crate::dock::Lent>,
    /// What the dock shows full screen in the conversation's place, a lent terminal or Claude's browser tab, if it shows one.
    pub full: Option<crate::pane::Pane>,
    /// The lent terminal the dock last showed, which its header button shows again.
    pub dock_front: Option<u32>,
    /// The review the dock lists (`Pane::Review`): its call's id and the row it is at (`findings_view.rs`). One that arrived
    /// before the page measured is kept in `findings_wait` until it has room.
    pub findings_call: Option<(String, usize)>,
    pub findings_wait: Option<(String, usize)>,
    /// What the sidebar's Agents was last told of this chat: its state, name and what it does, and whether a card of its
    /// own waits for you (`AgentReport::asking`).
    pub(crate) agent: Option<(String, String, Option<String>, bool)>,
    /// And the session and account it was told with them, by name (`Some(None)` the default one), for the other Claude
    /// Code sessions that list and message this chat through Wings, and the agent's mark, which a switch before the first
    /// message changes.
    told: (Option<String>, Option<Option<String>>, Option<&'static str>),
    /// The session of the agent that opened this chat (`open_chat`), which Wings lists it under.
    pub(crate) opener: Option<String>,
    /// What the tab was last named, none for its view's title.
    titled: Option<String>,
    /// The chat was in front since its turn last ended, so how the turn ended no longer needs you (`report_agent`).
    seen: bool,
    pub(crate) input: Option<crate::link::Input>,
    /// The provider the tab's args name when it isn't Claude Code (`<plugin>/<id>`): one that streams `wings.session.v1`
    /// frames and answers the contract's calls itself, which the chat runs its session through.
    pub(crate) provider: Option<String>,
    /// A new chat still to be switched to the model and effort you last picked under its account, once both its Claude
    /// Code and its account are known (`restore_choice`).
    pub(crate) choice_due: bool,
    /// Enter was pressed while the agent starts: the draft stays in the box and goes once it runs, unless you edit it first.
    pub(crate) send_due: bool,
    /// The session a chat resumed, whose own last pick (`prefs::session_choice`) it comes back on instead of its account's.
    pub(crate) choice_session: Option<String>,
    /// Each request the chat writes gets the next number, for its id.
    pub(crate) requests: u32,
    /// Which start of Claude Code the page shows: one started before it is let go of, and its lines are dropped.
    pub(crate) run: u32,
    /// The folder Claude Code runs in.
    pub cwd: String,
    program: String,
    /// The Claude Code account you picked for this tab's new chats, by name, `Some(None)` being the default one. None
    /// until you pick one: a new chat then runs under its project's account.
    pub picked: Option<Option<String>>,
    /// The tab's args said to bring the session it resumes to the picked account (`open_chat`): its transcript is copied
    /// there, so the session goes on under that account and not the one it ran in.
    bring: bool,
    /// The message a tab opened with `prompt` in its args sends as its first, taken by the start that sends it.
    pub first_prompt: Option<String>,
    /// The sign-in `/login` or the Sign in button started (`signin.rs`).
    pub signin: crate::signin::SignIn,
    /// `prefs::login_hidden`.
    pub login_hidden: String,
    /// That message is a tool's (`open_chat`), not something you wrote, which Claude Code is told when it is sent.
    first_relayed: bool,
    /// The message `take_agent_message` is sending now, which is another agent's and goes to Claude Code as not yours.
    relaying: bool,
    /// That message has gone to Claude Code, in this run of the tab or an earlier one: kept with the tab so a restart never
    /// sends it again.
    pub prompted: bool,
    /// The reset (ms) a wait for a usage limit was armed for before the tab last closed, which the next start arms again
    /// (`limit_view.rs`).
    pub limit_resume: Option<f64>,
    /// Whether the chat goes on by itself once a limit resets, and when it last did (ms).
    pub auto_continue: crate::limit_wait::Choice,
    pub auto_sent: f64,
    /// The Claude Code accounts there are, for the picker in the message box. Empty until Wings lists them, and in a
    /// Wings that won't.
    pub accounts: Vec<host::AccountChoice>,
    /// The comments left on lines in Wings' diff viewer for this chat, which go with the next message (`review.rs`).
    pub review: Vec<crate::review::Comment>,
    /// Why a comment wasn't kept, shown by the comments until you act on them (`review::FULL`).
    pub review_note: Option<String>,
    /// Why Wings refused to save the tab's state, which the tab would lose on a restart. Cleared by the next save that works.
    pub save_error: Option<String>,
    /// Which plan is open as a document, and the comment being written on it (`plan_doc_view.rs`).
    pub plan_view: crate::plan_doc::View,
    /// Your answer for the folder's trust, and the card that asks it (`trust.rs`).
    pub trust: crate::trust::Trust,
}

thread_local! {
    static CHAT: RefCell<Chat> = RefCell::new(Chat {
        session: Session::default(),
        draft: String::new(),
        slash_all: false,
        menu_reload: Default::default(),
        images: Vec::new(),
        image_note: None,
        shown: PAGE,
        until: None,
        scrolled_up: false,
        refs: crate::refs::Refs::default(),
        folder: String::new(),
        state: State::Starting,
        detailed: false,
        show_thinking: false,
        search: Default::default(),
        bookmarks: Default::default(),
        opens: crate::folds::Opens::default(),
        fold_reports: false,
        text_scale: 1.0,
        panel: None,
        panel_week: false,
        plugins: None,
        picture: None,
        open_steps: HashSet::new(),
        open_outputs: HashSet::new(),
        files: Files::default(),
        issues: Default::default(),
        drafts: HashMap::new(),
        todos_folded: false,
        todos_opened: None,
        doing: (String::new(), 0),
        task: None,
        dirs: Vec::new(),
        home: None,
        project_chat: crate::threads::FIRST.to_owned(),
        home_dirs: Vec::new(),
        home_next: None,
        thread: None,
        thread_stopped: false,
        project_choice: Default::default(),
        remote_name: None,
        agent_type: None,
        fork_from: None,
        fork_ask: false,
        model_dialog: false,
        help: None,
        forked_from: None,
        narrow: None,
        head_narrow: [None; 2],
        card_fits: false,
        diff_split: false,
        wrap_code: false,
        panel_closed: Vec::new(),
        backdrop: None,
        pane: None,
        pane_width: None,
        tab_width: None,
        pane_narrow: None,
        opened: Vec::new(),
        linked: Vec::new(),
        in_pane: false,
        blocked_shown: None,
        usage_open: false,
        chat_width: "reading".to_owned(),
        usage_in_ring: false,
        project_tabs: Vec::new(),
        message_to: None,
        reviewing: Vec::new(),
        counting: false,
        count_next: None,
        branch: None,
        uncommitted: None,
        lent: Vec::new(),
        full: None,
        dock_front: None,
        findings_call: None,
        findings_wait: None,
        agent: None,
        told: (None, None, None),
        opener: None,
        titled: None,
        seen: false,
        input: None,
        provider: None,
        choice_due: false,
        send_due: false,
        choice_session: None,
        requests: 0,
        run: 0,
        cwd: String::new(),
        program: "claude".into(),
        picked: None,
        bring: false,
        first_prompt: None,
        signin: Default::default(),
        login_hidden: String::new(),
        first_relayed: false,
        relaying: false,
        prompted: false,
        limit_resume: None,
        auto_continue: Default::default(),
        auto_sent: f64::NEG_INFINITY,
        accounts: Vec::new(),
        review: Vec::new(),
        review_note: None,
        save_error: None,
        plan_view: Default::default(),
        trust: Default::default(),
    });
}

pub fn with<T>(change: impl FnOnce(&mut Chat) -> T) -> T {
    CHAT.with(|chat| change(&mut chat.borrow_mut()))
}

/// The Claude Code account a program for `session` runs under: the one its transcript is in, else the one you picked
/// for this tab, else its project's.
pub fn account(c: &Chat, session: Option<&str>) -> host::Account {
    match &c.picked {
        Some(name) if c.bring => host::Account::picked_bringing(session, name.as_deref()),
        Some(name) => host::Account::picked(session, name.as_deref()),
        None => host::Account::of_session(session),
    }
}

/// `account`, without the copy of the session's transcript that a picked account brings it into: for what only reads or
/// writes the account's settings, which has to leave the transcripts alone.
pub(crate) fn settings_account(c: &Chat, session: Option<&str>) -> host::Account {
    match &c.picked {
        Some(name) => host::Account::picked(session.filter(|_| !c.bring), name.as_deref()),
        None => host::Account::of_session(session),
    }
}

/// What a tab keeps of the account you picked: `{ "name": ... }`, or null for none.
fn picked_json(picked: &Option<Option<String>>) -> Value {
    picked.as_ref().map_or(Value::Null, |name| json!({ "name": name }))
}

/// The account a link opens under, as `picked_json` gives it: the one picked for this tab, else the one the chat runs under.
pub(crate) fn link_account(c: &Chat) -> Value {
    match (&c.picked, current_account(c)) {
        (Some(_), _) => picked_json(&c.picked),
        (None, Some(name)) => json!({ "name": name }),
        (None, None) => Value::Null,
    }
}

/// A click on a link in a chat: an artifact opens in the Browser under this chat's account, an address a Wings plugin
/// handles (a pull request in the PR tracker) in that plugin, any other link in the system browser.
pub(crate) fn open_link(href: &str) {
    if !hook_link(href) {
        host::open_url(href);
    }
}

/// Opens `url` in the Wings plugin that handles it, or in the system browser when none does. The plugin's call is made now,
/// as Wings opens a link only right after the click that asked.
pub(crate) fn open_in_plugin_or_browser(url: &str) {
    let opening = host::open_link(url);
    let url = url.to_owned();
    task::spawn(async move {
        if opening.await.is_err() {
            host::open_url(&url);
        }
    });
}

/// The account a link on this page opens under: on a subagent's page the one its chat said, else this chat's.
fn page_account() -> Value {
    crate::subagent_tab::with(|tab| tab.state["account"].clone()).unwrap_or_else(|| with(|c| link_account(c)))
}

/// The name of the chat's page that a link on this page belongs to (`subagents::chat_page`): this chat's, or the chat a
/// subagent's page belongs to. None while the chat has no session, which is when it takes no name.
fn page_opener() -> Option<String> {
    let session = crate::subagent_tab::with(|tab| tab.session.clone()).unwrap_or_else(|| with(|c| c.session.id.clone().unwrap_or_default()));
    (!session.is_empty()).then(|| crate::subagents::chat_page(&session))
}

/// Opens `href` when the chat has a place for it, and says whether it did: the markdown's link hook. An artifact link opens
/// in the Browser under its account; any other https link in the plugin that handles it, else the browser (`open_in_plugin_or_browser`).
pub(crate) fn hook_link(href: &str) -> bool {
    if crate::artifact::open_link(href, &page_account(), page_opener().as_deref()) {
        return true;
    }
    if !href.starts_with("https://") {
        return false;
    }
    open_in_plugin_or_browser(href);
    true
}

/// The account this chat's links open under, for its subagents' pages (`subagent_relay`).
pub(crate) fn links_account() -> Value {
    with(|c| link_account(c))
}

/// Opens the artifact at `url` in the Browser beside this chat, from the pill's menu.
pub(crate) fn open_artifact(url: &str) {
    crate::artifact::open_link(url, &with(|c| link_account(c)), page_opener().as_deref());
}

/// Signs in to claude.ai in the Browser beside this chat, as the account its links open under.
pub(crate) fn sign_in_to_claude_ai() {
    crate::artifact::sign_in(with(|c| link_account(c))["name"].as_str());
}

/// The account a tab's saved state or its args picked: `{ "name": null | "<name>" }`.
fn picked_of(saved: &Value, args: &Value) -> Option<Option<String>> {
    let pick = saved.get("account").filter(|pick| pick.is_object()).or_else(|| args.get("account").filter(|pick| pick.is_object()))?;
    Some(pick["name"].as_str().map(str::to_owned))
}

#[cfg(not(any(feature = "subagent", feature = "pane")))]
#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    // A subagent's tab is a page of this view too, opened with the subagent in its args.
    if crate::subagent_tab::start() {
        return;
    }
    wings_plugin::run_filled(crate::view::view);
    wings_plugin::markdown::set_link_hook(hook_link);
    wings_plugin::markdown::set_link_card(crate::refs_view::link_card);
    crate::subagent_relay::start();
    crate::link::listen();
    crate::auto_continue::start();
    crate::mod_pane::start();
    with(|c| {
        c.detailed = prefs::detailed().get();
        c.show_thinking = prefs::thinking().get();
        c.text_scale = prefs::scale_of(&prefs::text_size().get());
        c.diff_split = prefs::diff_split().get();
        c.wrap_code = prefs::wrap_code().get();
        c.panel_closed = prefs::panel_closed().get();
        c.backdrop = prefs::backdrop(&prefs::background().get());
        c.login_hidden = prefs::login_hidden().get();
        c.chat_width = prefs::chat_width().get();
        c.usage_in_ring = prefs::usage_in_ring().get();
    });
    prefs::usage_in_ring().on_change(|on| with(|c| c.usage_in_ring = *on));
    prefs::chat_width().on_change(|width| with(|c| c.chat_width = width.clone()));
    prefs::text_size().on_change(|size| with(|c| c.text_scale = prefs::scale_of(size)));
    crate::place::show(prefs::place_card().get());
    prefs::place_card().on_change(|open| crate::place::show(*open));
    prefs::diff_split().on_change(|split| with(|c| c.diff_split = *split));
    prefs::wrap_code().on_change(|wrap| with(|c| c.wrap_code = *wrap));
    prefs::panel_closed().on_change(|closed| with(|c| c.panel_closed = closed.clone()));
    prefs::background().on_change(|kind| with(|c| c.backdrop = prefs::backdrop(kind)));
    prefs::login_hidden().on_change(|key| with(|c| c.login_hidden = key.clone()));
    // A commit, checkout or reset in the chat's repo changes which of Claude's edits aren't committed.
    git::on_change(|_, roots| async move {
        let (run, cwd) = with(|c| (c.run, c.cwd.clone()));
        if roots.iter().any(|root| wings_plugin::paths::within(root, &cwd)) {
            load_git(run, cwd);
        }
    });
    // Which Claude Code this is, and whether a newer one is out, for the header's pill: once now, then hourly in front.
    crate::claude_version::start();
    crate::open_in::start();
    wings_plugin::poll::while_focused(crate::refs_view::ISSUES_EVERY_MS, false, crate::refs_view::refresh_issues);
    wings_plugin::poll::while_focused(crate::pull::EVERY_MS, false, crate::pull::tick);
    wings_plugin::poll::while_focused(EDITED_FILES_EVERY_MS, false, check_edited_files);
    // The cache clock in the session panel counts down: a tick only has the page drawn again, and only while Wings is in front.
    wings_plugin::poll::while_focused(crate::spend::CACHE_TICK_MS, false, || {});
    crate::terminals::start();
    crate::peers::start();
    // The project's terminal tabs lent to this chat, Claude's own among them.
    host::on_terminals(|listed| with(|c| crate::dock::heard(c, listed.iter().filter_map(crate::dock::Lent::of).collect())));
    host::on_tabs(crate::browsing::heard);
    host::on_placed(|placed, _| with(|c| c.in_pane = placed == "pane"));
    host::on_project_tabs(crate::project_tabs::heard);
    host::on_agent_message(take_agent_message);
    // A click on a thread under the project in the sidebar shows this tab, and the pane opens on that thread.
    crate::threads_pane::listen();
    follow_focus();
    messages::on(crate::review::EVENT, review_comment);
    messages::on(crate::review::VIEWER_EVENT, viewer_comment);
    // The clicks were made against the old setting, so they go with it.
    prefs::detailed().on_change(|detailed| {
        with(|c| {
            c.detailed = *detailed;
            c.open_steps.clear();
            c.open_outputs.clear();
        });
        crate::live_output::follow();
    });
    prefs::thinking().on_change(|thinking| {
        with(|c| {
            c.show_thinking = *thinking;
            c.open_outputs.clear();
        })
    });
    crate::folds::follow();
    task::spawn(open());
}

/// Finds the folder and the session the tab is for, and starts Claude Code there.
async fn open() {
    let args = host::view_args().unwrap_or(Value::Null);
    let saved = host::tab_state().await.unwrap_or(Value::Null);
    open_with(args, saved).await;
}

/// The message a new chat sends first: the `prompt` in its args, as another plugin (Schedules) opens a chat to run it.
/// Only a new session gets it, and only once: a tab that saved a session or that it was sent in, a resumed session and a
/// fork get nothing, since the tab's saved state, not its args, is what a restart goes on from.
fn first_prompt(saved: &Value, args: &Value, how: &Launch) -> Option<String> {
    let new = saved["sessionId"].is_null() && saved["prompted"] != true && args["resume"].is_null() && !how.fork;
    args["prompt"].as_str().filter(|prompt| new && !prompt.trim().is_empty()).map(str::to_owned)
}

/// `open`, for the args the tab was opened with and the state it saved.
pub(crate) async fn open_with(args: Value, saved: Value) {
    let resume = saved["sessionId"].as_str().or(args["resume"].as_str()).map(str::to_owned);
    // A fork opened beside a chat in use (`fork_beside`) starts as one only the first time: after a restart the tab goes on
    // with the session it saved.
    let how = match saved["sessionId"].as_str() {
        Some(_) => Launch::default(),
        None => Launch { fork: args["fork"] == true, before: args["before"].as_str().map(str::to_owned) },
    };
    let dirs = if saved["dirs"].is_array() { &saved["dirs"] } else { &args["dirs"] };
    let dirs: Vec<String> = dirs.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    let moved = saved["cwd"].as_str().filter(|cwd| !cwd.is_empty());
    crate::worktree::restore(moved);
    // A tab saved before it kept its folder is found by the folder its session ran in, never by the project on screen,
    // which may be another one.
    let ran_in = match (moved, saved["sessionId"].as_str()) {
        (None, Some(id)) => session_folder(id).await,
        _ => None,
    };
    let cwd = match moved.map(str::to_owned).or(ran_in).or_else(|| args["cwd"].as_str().map(str::to_owned)) {
        Some(cwd) => cwd,
        None => match host::project().await.ok().and_then(|project| project["path"].as_str().map(str::to_owned)) {
            Some(path) => path,
            None => return with(|c| c.state = State::Failed("Open a project first. A chat runs Claude Code in a project's folder.".into())),
        },
    };
    // An unknown program is refused by the Claude Code plugin's `start`, which names it.
    let program = args["program"].as_str().unwrap_or("claude").to_owned();
    let picked = picked_of(&saved, &args);
    let prompt = first_prompt(&saved, &args, &how);
    // The agent: the one the tab saved or was opened with, and for a chat nothing names one for, the one the last chat started with.
    let named = saved["agentProvider"].as_str().or(args["provider"].as_str());
    // A thread's args name its home too, but it is a chat in one repo's worktree, not the home's coordinator.
    let thread = saved["thread"].as_str().or(args["thread"].as_str()).zip(saved["threadHome"].as_str().or(args["home"].as_str())).map(|(id, home)| (id.to_owned(), home.to_owned()));
    let home = saved["home"].as_str().or(args["home"].as_str().filter(|_| thread.is_none())).map(str::to_owned);
    let project_chat = saved["projectChat"].as_str().or(args["chat"].as_str()).filter(|chat| !chat.is_empty()).unwrap_or(crate::threads::FIRST).to_owned();
    // A new thread starts on the model and effort `start_thread` read from the project's, a new project chat on the project's.
    let project_choice: std::collections::BTreeMap<String, String> = match (&thread, &home, &resume) {
        (Some(_), _, None) => [("model", &args["model"]), ("effort", &args["effort"])].into_iter().filter_map(|(key, value)| Some((key.to_owned(), value.as_str()?.to_owned()))).collect(),
        (None, Some(home), None) => crate::threads::kv::get(&crate::threads::models_key(home))["chat"].as_str().map(|model| ("model".to_owned(), model.to_owned())).into_iter().collect(),
        _ => Default::default(),
    };
    let home_dirs = match &home {
        Some(id) => host::projects().await.ok().and_then(|projects| crate::coordinator::repos(projects.as_array().map_or(&[], Vec::as_slice), id)).unwrap_or_default(),
        None => Vec::new(),
    };
    // A project's coordinator is Claude Code, whatever agent was saved or last used.
    let provider = match named {
        _ if home.is_some() => None,
        Some(named) => Some(named.to_owned()).filter(|provider| provider != crate::link::PROVIDER),
        None if saved.as_object().is_none_or(|saved| saved.is_empty()) && resume.is_none() && !how.fork && args["prompt"].is_null() && args["account"].is_null() => crate::agents::default_provider_listed().await,
        None => None,
    };
    with(|c| {
        c.project_choice = project_choice;
        c.prompted = c.prompted || saved["prompted"] == true || prompt.is_some();
        c.limit_resume = saved["limitArmed"].as_f64();
        c.review = crate::review::from_json(&saved["reviewComments"]);
        c.first_prompt = prompt;
        c.first_relayed = args["relayed"] == true;
        c.opener = saved["openedBy"].as_str().or(args["openedBy"].as_str()).map(str::to_owned);
        // A chat opened with a `draft` (the artifact's "Ask Claude") starts with it in the message box, unsent.
        if let Some(draft) = args["draft"].as_str().filter(|_| saved["sessionId"].is_null()) {
            c.draft = draft.to_owned();
        }
        c.folder = basename(&cwd).to_owned();
        c.cwd = cwd;
        c.program = program;
        c.dirs = dirs;
        c.home = home;
        c.project_chat = project_chat;
        c.thread = thread;
        c.home_dirs = home_dirs;
        c.agent_type = saved["agent"].as_str().or(args["agent"].as_str()).map(str::to_owned);
        c.picked = picked;
        c.bring = args["bring"] == true;
        c.forked_from = args["forkedFrom"].as_str().filter(|_| how.fork).map(str::to_owned);
        c.provider = provider;
    });
    if with(|c| c.home.is_some()) {
        crate::coordinator::watch();
        crate::threads_pane::refresh();
    }
    // After an update or restart of the plugin or of Wings, the Claude Code this tab ran is still going: the chat takes
    // it over, and never starts a second one on its session. A fork is a new session, while the chat it came from still
    // runs the one it copies.
    if !how.fork && crate::reattach::take_over(resume.clone()).await {
        return;
    }
    // One the Claude Code plugin runs for it goes on too: the chat follows it again.
    // Tabs saved by 0.2.202 keep the key as "provider": read that too for one release (then delete it), or an update drops
    // the chats running.
    let key = saved["claudeCodeSession"].as_str().or(saved["provider"].as_str()).filter(|_| !how.fork);
    if let Some(key) = key
        && crate::reattach::follow_again(key, resume.clone()).await
    {
        return;
    }
    launch_with(resume, how);
}

/// The folder the session `id` was started in: the `cwd` its transcript's first entries carry.
async fn session_folder(id: &str) -> Option<String> {
    let entries = host::transcript_cut(id, &["user", "assistant"], HISTORY_ALL, HISTORY_CUT).await.ok()?;
    entries.as_array()?.iter().find_map(|entry| entry["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(str::to_owned))
}

/// Starts Claude Code again on the chat's session with `text` as its first message, `relayed` when it isn't yours: a thread
/// its project chat stopped goes on.
pub(crate) fn go_on_with(text: String, relayed: bool) {
    let Some(session) = with(|c| {
        let session = c.session.id.clone()?;
        (c.first_prompt, c.first_relayed, c.thread_stopped) = (Some(text), relayed, false);
        Some(session)
    }) else {
        return;
    };
    launch(Some(session));
}

/// Starts Claude Code anew in the tab, going on with `resume` or in a new session, in place of the one running.
pub(crate) fn launch(resume: Option<String>) {
    launch_with(resume, Launch::default());
}

/// `launch`, as a copy of the session when `how` says so, and with the folders you added.
pub fn launch_with(resume: Option<String>, how: Launch) {
    crate::claude_version::launched();
    let (run, cwd) = with(|c| {
        if how.fork {
            // A fork in a new tab has no conversation yet to name it by: the chat it came from named it.
            c.forked_from = Some(name(c).or_else(|| c.forked_from.clone()).unwrap_or_else(|| "an earlier session".into()));
        }
        (begin(c), c.cwd.clone())
    });
    load_git(run, cwd.clone());
    if let Some(provider) = with(|c| c.provider.clone()) {
        return task::spawn(start_provider(run, provider, cwd, resume));
    }
    task::spawn(async move {
        if let Some(id) = &resume {
            if let Ok(entries) = host::transcript_cut(id, &HISTORY_KINDS, HISTORY_ALL, HISTORY_CUT).await {
                let moved = with(|c| {
                    if c.run != run {
                        return None;
                    }
                    let read = entries.as_array().map(Vec::as_slice).unwrap_or_default();
                    c.session.read_back(read);
                    // Claude Code starts again with no turn under way: the last one ended too.
                    if let Some(last) = c.session.take_in_read(read) {
                        c.session.end_read_turn(last);
                    }
                    // The process that ran a call with no result here is gone.
                    c.session.stop_replayed();
                    Some((c.session.moved.take(), c.session.started_in.clone()))
                });
                // A resumed session goes on in the worktree it was last moved to, whatever folder Claude Code starts in, and
                // where it started once that worktree is gone. Else git is asked again about the files the session changed,
                // which it now knows.
                if let Some((moved, started)) = moved {
                    let follows = moved.is_some();
                    let folder = still_there(moved.unwrap_or_else(|| cwd.clone()), started).await;
                    if !((follows || folder != cwd) && move_to(run, folder)) {
                        load_git(run, cwd);
                    }
                }
            }
            with(|c| c.session.id = Some(id.clone()));
        }
        save_tab();
        // In a folder Claude Code doesn't trust yet, the trust card asks first, and its click starts it.
        if let Some(grant) = crate::trust::settle(run, resume.as_deref(), &how).await {
            start_claude(run, resume, how, grant).await;
        }
    });
}

/// Starts Claude Code `run` in the tab, going on with `resume` as `how` says, with the folder's trust as `grant` has it.
pub(crate) async fn start_claude(run: u32, resume: Option<String>, how: Launch, grant: crate::trust::Grant) {
    let (cwd, program, start_mode, dirs, agent, brought) = with(|c| {
        let dirs: Vec<String> = c.home_dirs.iter().chain(c.dirs.iter().filter(|dir| !c.home_dirs.contains(dir))).cloned().collect();
        (c.cwd.clone(), c.program.clone(), c.session.start_mode.clone(), dirs, c.agent_type.clone(), c.bring)
    });
    // Each value joined to its flag: Wings passes a program nothing else.
    let mut flags: Vec<String> = fork::flags(resume.as_deref(), &how, &dirs, brought).into_iter().collect();
    // A session that starts again keeps the agent it was started as.
    flags.extend(fork::agent_flag(agent.as_deref()));
    flags.extend(grant.flag());
    // Under the account the session's transcript is in, which a plain `claude --resume` would not find if it isn't the
    // default one; a new chat gets the account you picked, else its project's, as a terminal there does.
    let (account, account_params) = with(|c| {
        // A resumed or forked session comes back on what was last picked in it: Claude Code keeps the model it sent a
        // message on, but a pick before one, and the effort, are lost on resume.
        c.choice_due = true;
        c.choice_session = resume.clone();
        (account(c, resume.as_deref()), account_params(c, resume.as_deref()))
    });
    load_accounts(run, resume.as_deref(), cwd.clone());
    // A fork before a message asks for its rewind as it starts, as the opening requests do: the fork is a new session.
    let own = prefs::project_tools().get();
    let projects = match own.is_empty() {
        true => Value::Null,
        false => host::projects().await.unwrap_or_default(),
    };
    let tools = prefs::tool_search(&prefs::tools().get(), &own, projects.as_array().map_or(&[], Vec::as_slice), &cwd);
    let thread_title = project_names().await;
    let opening = Session::opening(start_mode.as_deref(), grant.trusted(&cwd), tools, prefs::checklist().get())
        + &with(|c| fork::opening(&how, &c.session.prompts))
        + &with(|c| name_thread(c, thread_title.as_deref()))
        + &with(remote_on_start);
    // A chat opened with a prompt sends it with its start, as your first message: the start's input is what Claude Code reads
    // first. The model and effort you last picked go with the start too, before it.
    let accounts = match resume {
        None => host::accounts_under(&account, &cwd).await.unwrap_or_default(),
        Some(_) => Vec::new(),
    };
    let choice = with(|c| opening_choice(c, accounts, &prefs::model_choice().get(), &prefs::session_choice().get()));
    // The Claude Code plugin runs it in its main, in Wings' terminal server, so the turn goes on while Wings or either
    // plugin restarts or updates, and this tab follows it again after.
    if !crate::link::provider_on().await {
        return with(|c| if c.run == run { c.state = State::Failed(NO_PROVIDER.into()) });
    }
    // A start that a later one replaced while it got ready, as a double click does, starts nothing: the later one goes on,
    // with the first message. Its `begin` couldn't stop this one, which had no input yet.
    let Some((prompt, relayed)) = with(|c| (c.run == run).then(|| (c.first_prompt.take(), c.first_relayed))) else {
        return;
    };
    let opening = opening + &choice + &prompt.as_deref().map(|text| with(|c| first_message(c, text))).unwrap_or_default();
    let (key, running) = match crate::link::start(&program, &flags, &cwd, &opening, resume.as_deref(), account_params).await {
        Ok(started) => started,
        Err(error) => return with(|c| if c.run == run { c.state = State::Failed(error) }),
    };
    // Replaced while it started: the later start is handed this Claude Code if it goes on with the same session, and one
    // no chat follows stops by itself.
    if with(|c| c.run != run) {
        return;
    }
    // The session's Claude Code ran already with no chat following it, as one a page started just before it was replaced
    // does: the chat follows it as a page that opens in place of another does, and sends the first message once it does.
    if running {
        with(|c| (c.first_prompt, c.first_relayed) = (prompt, relayed));
        if !crate::reattach::follow_again(&key, resume).await {
            with(|c| if c.run == run { c.state = State::Failed("Claude Code stopped as it started".into()) });
        }
        return;
    }
    let Some(attached) = crate::link::attach(&key).await else {
        return with(|c| if c.run == run { c.state = State::Failed("Claude Code stopped as it started".into()) });
    };
    let input = crate::link::Input::Provider(key.clone());
    crate::reattach::started(run, input.clone());
    let from = attached.heard + attached.lines.len() as u64;
    let ended = crate::link::go_later(run, &key);
    with(|c| if c.run == run { c.input = Some(input.clone()) });
    save_tab();
    task::spawn(async move {
        if let Some(id) = resume.filter(|_| !how.fork) {
            if attached.lines.is_empty() {
                crate::link::first_held().await;
            }
            read_missed(run, &id, &attached.lines).await;
        }
        attached.lines.iter().for_each(|line| hear(run, line));
        crate::link::release(run, &key, from, false);
    });
    follow(run, input, ended).await;
}

/// How many of the newest entries `read_missed` reads: a Claude Code that is ending writes a few.
const MISSED_LAST: u32 = 100;

/// Reads what the Claude Code before wrote in the transcript of `id` since the chat read it back, once the new one, whose
/// first `lines` these are, has read it too: a chat that started again while the one before still ended lost its last
/// reply.
async fn read_missed(run: u32, id: &str, lines: &[Value]) {
    let Ok(entries) = host::transcript_cut(id, &HISTORY_KINDS, MISSED_LAST, HISTORY_CUT).await else { return };
    let mut heard = crate::link::held_uuids();
    heard.extend(lines.iter().filter_map(|line| line["uuid"].as_str().map(str::to_owned)));
    with(|c| {
        if c.run == run {
            c.session.take_in_missed(entries.as_array().map(Vec::as_slice).unwrap_or_default(), &heard);
        }
    });
}

/// Starts the session `run` through `provider`, one that streams `wings.session.v1` frames itself, in `cwd`, or goes on
/// with `resume`.
async fn start_provider(run: u32, provider: String, cwd: String, resume: Option<String>) {
    match crate::link::start_session(run, &provider, &cwd, resume.as_deref()).await {
        Ok((input, ended)) => {
            save_tab();
            // A chat opened with a prompt (`open_chat`, Schedules) sends it as your first message, as one typed would go.
            if let Some(text) = with(|c| c.first_prompt.take()) {
                call_session(&input, "send", json!({ "text": text, "files": [], "delivery": "queue" }));
            }
            crate::agents::load_models(run, provider);
            follow(run, input, ended).await;
        }
        Err(error) => {
            crate::agents::note_failed(&provider, &error);
            with(|c| if c.run == run { c.state = State::Failed(error) })
        }
    }
}

/// One frame of the session the start `run` follows, from a provider that sends `wings.session.v1` frames itself.
pub(crate) fn hear_frame(run: u32, frame: &Value) {
    let Some(frame) = wings_plugin::session_provider::Frame::from_json(frame) else { return };
    let named = with(|c| {
        if c.run != run {
            return false;
        }
        c.session.now = host::now() as u64;
        let before = c.session.id.clone();
        c.session.frame(frame);
        let doing = c.session.activity();
        if doing != c.doing.0 {
            c.doing = (doing, host::now() as u64);
        }
        c.session.id != before
    });
    if named {
        save_tab();
    }
    report_agent();
}

/// The session of a provider that answers the contract's calls itself, when the chat runs one: what its `call` goes to.
fn session_input() -> Option<crate::link::Input> {
    with(|c| c.input.clone().filter(|input| input.session().is_some()))
}

/// Calls `method` with `params` on the session of such a provider, and shows why when it fails.
fn call_session(input: &crate::link::Input, method: &str, params: Value) {
    let Some(answer) = input.call(method, params) else { return };
    task::spawn(async move {
        if let Err(error) = answer.await {
            with(|c| c.session.say(Item::Error(error)));
        }
    });
}

/// Answers the request `request` of such a provider with the option that does `effect` (or, for a plan, the one named
/// `named`), with the words typed and the questions' answers.
fn answer_session(input: &crate::link::Input, request: &str, effects: &[Effect], named: Option<&str>, feedback: &str, values: Option<Value>) {
    let option = with(|c| {
        let asked = c.session.conversation.requests.iter().find(|open| open.id == request)?;
        let option = named.and_then(|named| asked.options.iter().find(|option| option.id == named)).or_else(|| effects.iter().find_map(|effect| asked.options.iter().find(|option| option.effect == *effect)));
        // Never the first option as a stand-in: a deny that finds none must not send an Allow.
        Some(option.map(|option| option.id.clone()))
    });
    let Some(option) = option else { return };
    let Some(option) = option else {
        let provider = input.session().map_or_else(|| "The provider".to_owned(), |(provider, _)| crate::link::agent_name(Some(provider)));
        let to = if effects.contains(&Effect::Deny) { "deny" } else { "answer" };
        return with(|c| c.session.say(Item::Error(format!("{provider} offers no option to {to} this"))));
    };
    with(|c| c.drafts.remove(request));
    let mut params = json!({ "request": request, "option": option });
    if !feedback.trim().is_empty() {
        params["feedback"] = feedback.trim().into();
    }
    if let Some(values) = values {
        params["values"] = values;
    }
    call_session(input, "answer", params);
}

/// The answers of the open question `request` as a provider takes them: each question's labels picked (or the values they
/// carry) and its other text, by the question's id. None while one has none.
fn session_values(c: &Chat, request: &str) -> Option<Value> {
    let asked = c.session.conversation.requests.iter().find(|open| open.id == request)?;
    let draft = c.drafts.get(request)?;
    let mut values = serde_json::Map::new();
    for (q, question) in asked.questions.iter().enumerate() {
        let mut said: Vec<Value> = question.options.iter().enumerate().filter(|(o, _)| draft.is_picked(q, *o)).map(|(_, option)| option.value.clone().unwrap_or_else(|| option.label.clone()).into()).collect();
        said.extend(Some(draft.other(q).trim()).filter(|other| !other.is_empty()).map(Value::from));
        if said.is_empty() {
            return None;
        }
        values.insert(question.id.clone(), if question.multiple { Value::Array(said) } else { said.swap_remove(0) });
    }
    Some(Value::Object(values))
}

/// What a click or a key asks of the agent the chat runs. `act` turns it into lines of Claude Code's own protocol, or, for
/// a session of a provider that answers the contract's calls itself, into those calls. Every other thing a page writes to
/// Claude Code goes through `write`, which a provider's session refuses quietly.
enum Action<'a> {
    Send,
    Allow { request: &'a str, always: bool },
    Deny { request: &'a str },
    Submit { request: &'a str },
    Skip { request: &'a str },
    ApprovePlan { request: &'a str, mode: &'a str },
    KeepPlanning { request: &'a str },
    Interrupt,
    SetModel(&'a str),
    SetEffort(&'a str),
    SetMode(&'a str),
}

fn act(action: Action) {
    match session_input() {
        Some(input) => act_on_session(&input, action),
        None => act_on_claude(action),
    }
}

/// `action` as the contract's calls on the session of a provider that answers them itself.
fn act_on_session(input: &crate::link::Input, action: Action) {
    let refuse = [Effect::Deny, Effect::DenyAndStop];
    let feedback = |request: &str| with(|c| c.drafts.get(request).map(|draft| draft.feedback.clone()).unwrap_or_default());
    match action {
        Action::Send => send_to_session(input),
        Action::Allow { request, always } => {
            let effects = if always { [Effect::AllowAlways, Effect::AllowSession, Effect::AllowOnce] } else { [Effect::AllowOnce, Effect::AllowSession, Effect::AllowAlways] };
            answer_session(input, request, &effects, None, "", None);
        }
        Action::Deny { request } | Action::KeepPlanning { request } => answer_session(input, request, &refuse, None, &feedback(request), None),
        Action::Submit { request } => {
            let Some(values) = with(|c| session_values(c, request)) else { return };
            answer_session(input, request, &[Effect::AllowOnce, Effect::Other], None, "", Some(values));
        }
        Action::Skip { request } => answer_session(input, request, &refuse, None, "", None),
        Action::ApprovePlan { request, mode } => answer_session(input, request, &[Effect::AllowOnce, Effect::AllowSession], Some(mode), "", None),
        Action::Interrupt => call_session(input, "interrupt", json!({})),
        // Shown at once: the contract's `set` has no line to echo the pick back. Not kept for the next chat, as a Claude
        // chat's are (`keep_choice`): those are Claude's own model names and efforts, which another provider's are not.
        Action::SetModel(model) => {
            with(|c| c.session.model = Some(model.to_owned()));
            call_session(input, "set", json!({ "model": model }));
        }
        Action::SetEffort(effort) => {
            with(|c| c.session.effort = Some(effort.to_owned()));
            call_session(input, "set", json!({ "effort": effort }));
        }
        Action::SetMode(mode) => {
            with(|c| c.session.mode = Some(mode.to_owned()));
            call_session(input, "set", json!({ "mode": mode }));
        }
    }
}

/// `action` as the lines of Claude Code's own protocol.
fn act_on_claude(action: Action) {
    match action {
        Action::Send => send_to_claude(),
        Action::Allow { request, always } => write(|c, _| {
            let edited = c.drafts.remove(request).and_then(|draft| draft.edit);
            c.session.allow_edited(request, always, edited.as_deref())
        }),
        Action::Deny { request } => write(|c, _| {
            let draft = c.drafts.remove(request).unwrap_or_default();
            c.session.deny(request, &draft.feedback)
        }),
        Action::Submit { request } => write(|c, _| {
            let draft = c.drafts.get(request)?;
            let line = c.session.submit(request, draft)?;
            c.drafts.remove(request);
            Some(line)
        }),
        Action::Skip { request } => write(|c, _| {
            c.drafts.remove(request);
            c.session.deny(request, "The user skipped these questions without answering.")
        }),
        Action::ApprovePlan { request, mode } => write(|c, n| {
            c.drafts.remove(request);
            c.session.approve_plan(request, mode, n)
        }),
        Action::KeepPlanning { request } => {
            write(|c, _| {
                let draft = c.drafts.remove(request).unwrap_or_default();
                let said = if draft.feedback.trim().is_empty() { "The user wants you to keep planning. Don't start the work yet." } else { draft.feedback.as_str() };
                // The comments left on the plan are what to change.
                let said = crate::review::message(said, &crate::plan_doc::take(&mut c.review));
                c.session.deny(request, &said)
            });
            save_tab();
        }
        Action::Interrupt => write_commands(|c, n| c.session.provider().interrupt(n)),
        Action::SetModel(model) => {
            write_commands(|c, n| c.session.provider().pick_model(model, n));
            keep_choice("model", model);
            restore_once_running();
        }
        Action::SetEffort(effort) => {
            write_commands(|c, n| c.session.provider().pick_effort(effort, n));
            keep_choice("effort", effort);
            restore_once_running();
        }
        Action::SetMode(mode) => write_commands(|c, n| c.session.provider().set_mode(mode, n)),
    }
}

/// Said in place of a chat when the Claude Code plugin, which runs Claude Code for it, is turned off or not installed.
pub const NO_PROVIDER: &str = "The Claude Code plugin runs Claude Code for the chat. Turn it on in Settings, Plugins.";

/// `account`, as the Claude Code plugin's `start` takes it.
fn account_params(c: &Chat, session: Option<&str>) -> Value {
    match &c.picked {
        Some(name) => json!({ "session": session, "name": name, "pick": true, "bring": c.bring }),
        None => json!({ "session": session, "pick": false, "bring": false }),
    }
}

/// The lines that switch the chat to the model and effort you last picked, to go with its start: a resumed session's own
/// from `sessions`, a new chat's under the account it runs under, among `accounts`. Nothing when there is no choice kept.
fn opening_choice(c: &mut Chat, accounts: Vec<host::AccountChoice>, choices: &prefs::Choices, sessions: &prefs::Choices) -> String {
    if !accounts.is_empty() {
        c.accounts = accounts;
    }
    c.requests += 1;
    let n = c.requests;
    restore_from(c, n, choices, sessions).unwrap_or_default()
}

/// The line that sends `text` as the chat's first message, which is shown as yours at once.
fn first_message(c: &mut Chat, text: &str) -> String {
    c.requests += 1;
    let relayed = std::mem::take(&mut c.first_relayed);
    let line = lines(c.session.provider().send(Outgoing { text: text.to_owned(), relayed, ..Outgoing::default() }, WriteId { stamp: host::now() as u64, n: c.requests })).unwrap_or_default();
    c.doing = (c.session.activity(), host::now() as u64);
    line
}

/// Starts the chat over for a new start of Claude Code, in place of the one running: the number of that start.
pub(crate) fn begin(c: &mut Chat) -> u32 {
    if let Some(input) = c.input.take() {
        input.stop();
    }
    c.run += 1;
    composer::forget();
    c.session = Session::default();
    c.uncommitted = None;
    c.session.start_mode = prefs::start_mode();
    // A message held for a start that failed doesn't go by itself with a later one.
    c.send_due &= c.state == State::Starting;
    c.state = State::Starting;
    c.shown = PAGE;
    c.until = None;
    c.panel = None;
    c.plugins = None;
    c.picture = None;
    c.open_steps.clear();
    c.open_outputs.clear();
    c.drafts.clear();
    c.task = None;
    c.fork_from = None;
    c.fork_ask = false;
    c.model_dialog = false;
    c.help = None;
    c.message_to = None;
    c.trust.card = Default::default();
    // A wait for a usage limit that the tab kept across a restart of Wings goes on.
    crate::limit_view::resume(c);
    c.run
}

/// Follows the Claude Code of the start `run` until it ends.
pub(crate) async fn follow(run: u32, input: crate::link::Input, process: impl Future<Output = Result<Value, String>>) {
    let current = with(|c| {
        if c.run != run {
            return false;
        }
        c.input = Some(input.clone());
        c.state = State::Running;
        true
    });
    if !current {
        return input.stop();
    }
    write(restore_choice);
    ask_mods(run);
    // A call Claude Code asked about while no page followed it waits for the answer.
    crate::pass::settle();
    // A start handed a Claude Code that ran already wrote it no first message.
    if let Some(text) = with(|c| c.first_prompt.take()) {
        write(move |c, n| {
            let relayed = std::mem::take(&mut c.first_relayed);
            say(c, Outgoing { text, relayed, ..Outgoing::default() }, n)
        });
    }
    // A chat moved into a worktree sends its first message once Claude Code runs there.
    crate::worktree::started(run);
    if with(|c| std::mem::take(&mut c.send_due)) {
        send();
    }
    crate::auto_continue::started();
    let ended = match process.await {
        Ok(exit) if exit["code"] == 0 => State::Ended,
        Ok(exit) => State::Failed(why(&exit)),
        Err(error) => State::Failed(error),
    };
    let current = with(|c| {
        if c.run != run {
            return false;
        }
        c.session.stopped_running();
        c.input = None;
        // A thread stopped on purpose ended, whatever its exit: Wings kills one that doesn't finish.
        c.state = if c.thread_stopped { State::Ended } else { ended };
        true
    });
    if current {
        report_agent();
    }
}

/// What the tab keeps for when it opens again: the session, and the folders you added.
pub(crate) fn save_tab() {
    let (id, dirs, picked, prompted) = with(|c| (c.session.id.clone(), c.dirs.clone(), picked_json(&c.picked), c.prompted));
    let mut state = json!({ "sessionId": id, "dirs": dirs, "account": picked, "prompted": prompted });
    state["agent"] = with(|c| c.agent_type.clone()).into();
    state["home"] = with(|c| c.home.clone()).into();
    state["projectChat"] = with(|c| c.home.as_ref().map(|_| c.project_chat.clone())).into();
    state["thread"] = with(|c| c.thread.as_ref().map(|(id, _)| id.clone())).into();
    state["threadHome"] = with(|c| c.thread.as_ref().map(|(_, home)| home.clone())).into();
    // The agent that opened it, so a chat that comes back after a restart is still listed under it.
    state["openedBy"] = with(|c| c.opener.clone()).into();
    // Which agent runs it: a chat that was switched before its first message opens as the one it was switched to.
    state["agentProvider"] = with(|c| crate::agents::current(c).to_owned()).into();
    // The Claude Code plugin's session the chat follows, which a page that opens in its place follows again.
    state["claudeCodeSession"] = with(|c| crate::link::key(&c.input).map(str::to_owned)).into();
    // A hit usage limit's reset, armed or not, so its card comes back after Wings or the chat restarts.
    state["limitArmed"] = with(|c| c.session.limit.kept(&c.session.limits)).into();
    // Comments left in the diff viewer and not sent yet stay across a restart.
    state["reviewComments"] = with(|c| crate::review::to_json(&c.review));
    // The chat opens again in its own folder, not in the project on screen then: a session is found by its folder, and a
    // chat moved into a worktree is in that one.
    let cwd = with(|c| c.cwd.clone());
    if !cwd.is_empty() {
        state["cwd"] = cwd.into();
    }
    let saved = host::set_tab_state(&state);
    // A refused save is shown, not dropped: the tab would open again without what it holds. A page that is no tab (a
    // subagent's or a pane's sidebar runs this code too) has nothing to keep, so Wings' refusal there says nothing.
    task::spawn(async move {
        let error = saved.await.err().filter(|error| error != NOT_A_TAB);
        with(|c| c.save_error = error);
    });
}

/// What Wings answers a page that isn't a tab when it saves its tab's state.
const NOT_A_TAB: &str = "State can only be saved by a page shown as a tab or block";

/// How often the files the session changed are looked for on disk while Wings is in front.
const EDITED_FILES_EVERY_MS: u32 = 15_000;

/// Most files looked for at once: a session that changed more than this still checks them, a batch at a time.
const CHECKED_AT_ONCE: usize = 40;

/// Looks for each file the session changed on disk, since the list is made of Claude's own Write and Edit calls and never
/// hears of a file a shell `rm` took away: a file Claude made that is gone drops out, one that was there before shows as
/// deleted. `test -e` runs in the chat's folder, which Wings lets it name any path from.
pub(crate) fn check_edited_files() {
    let (cwd, paths) = with(|c| (c.cwd.clone(), c.session.edits.to_check()));
    if cwd.is_empty() || paths.is_empty() {
        return;
    }
    task::spawn(async move {
        for path in paths.into_iter().take(CHECKED_AT_ONCE) {
            // Exit 1 is "not there"; a refused or failed run says nothing, so the last answer stands.
            let Ok(out) = host::exec_in(&cwd, "test", &["-e", path.as_str()]).await else { continue };
            let gone = match out["code"].as_i64() {
                Some(0) => false,
                Some(1) => true,
                _ => continue,
            };
            with(|c| c.session.edits.set_gone(&path, gone));
        }
    });
}

/// The accounts, with the one the chat runs `session` under marked, for the header's account button. A Wings that doesn't
/// list them, or doesn't let the chat, leaves the button out. A chat that took over the Claude Code it ran before Wings
/// restarted asks too, or it would lose the button with the update.
pub(crate) fn load_accounts(run: u32, session: Option<&str>, folder: String) {
    let asked = with(|c| account(c, session));
    task::spawn(async move {
        if let Ok(accounts) = host::accounts_under(&asked, &folder).await {
            with(|c| {
                if c.run == run {
                    c.accounts = accounts;
                }
            });
            write(restore_choice);
        }
    });
}

/// The account this chat runs under, by name (None for the default one), once its accounts are known.
fn current_account(c: &Chat) -> Option<Option<String>> {
    c.accounts.iter().find(|account| account.current).map(|account| account.name.clone())
}

/// The lines that switch a new chat to the model and effort you last picked under its account, once.
fn restore_choice(c: &mut Chat, n: u32) -> Option<String> {
    restore_from(c, n, &prefs::model_choice().get(), &prefs::session_choice().get())
}

/// A new chat gets its account's pick in `choices`; a resumed one gets its own session's, in `sessions`, and a session
/// nothing was picked in is left as Claude Code resumed it.
fn restore_from(c: &mut Chat, n: u32, choices: &prefs::Choices, sessions: &prefs::Choices) -> Option<String> {
    let kept = match c.choice_session.clone() {
        Some(id) => {
            if !std::mem::replace(&mut c.choice_due, false) {
                return None;
            }
            sessions.get(&id)?.clone()
        }
        // A new thread or project chat: the project's choice, over its account's.
        None if c.choice_due && !c.project_choice.is_empty() => {
            c.choice_due = false;
            let mut kept = current_account(c).and_then(|account| choices.get(account.as_deref().unwrap_or_default()).cloned()).unwrap_or_default();
            kept.extend(c.project_choice.clone());
            kept
        }
        None => {
            let account = current_account(c).filter(|_| c.choice_due)?;
            c.choice_due = false;
            choices.get(account.as_deref().unwrap_or_default())?.clone()
        }
    };
    lines(c.session.provider().restore_choice(kept.get("model").map(String::as_str), kept.get("effort").map(String::as_str), n))
}

/// What the working tree changed since the last commit and the branch, for the side panel, and the project's files, for
/// @-mentions and the files a reply names. The files are git's own list, so ignored ones stay out, and one a shell command
/// made is in it too. Asked when the chat starts, when a call that can change files ends, and when a turn ends, not on a
/// timer. One count runs at a time: one asked for meanwhile runs once after it.
pub(crate) fn load_git(run: u32, cwd: String) {
    let start = with(|c| {
        if c.counting {
            c.count_next = Some((run, cwd.clone()));
        }
        !std::mem::replace(&mut c.counting, true)
    });
    if !start {
        return;
    }
    task::spawn(async move {
        let (mut run, mut cwd) = (run, cwd);
        loop {
            let branch = git::ok(&cwd, &["rev-parse", "--abbrev-ref", "HEAD"]).await;
            let listed = ["ls-files", "--cached", "--others", "--exclude-standard", "-z"];
            let (uncommitted, files) = wings_plugin::task::join(crate::uncommitted::read(&cwd), git::raw(&cwd, &listed)).await;
            let next = with(|c| {
                if c.run == run {
                    // A detached head has no branch to name.
                    c.branch = branch.filter(|name| !name.is_empty() && name != "HEAD");
                    c.uncommitted = uncommitted;
                    match &files {
                        // The same list as before is kept: building it takes 100 ms for 200,000 paths.
                        Ok(out) if c.files.is_from(out) => {}
                        Ok(out) => c.files = Files::from_git(out),
                        // Not a git folder, or no git: no menu, and nothing to tell.
                        Err(_) => c.files = Files::default(),
                    }
                }
                let next = c.count_next.take();
                c.counting = next.is_some();
                next
            });
            crate::pull::after_git();
            crate::place::refresh();
            let Some(next) = next else { break };
            (run, cwd) = next;
        }
    });
}

/// The end of what Claude Code printed to stderr, or its exit code.
fn why(exit: &Value) -> String {
    let said = exit["stderr"].as_str().unwrap_or_default().lines().rev().find(|line| !line.trim().is_empty()).map(str::trim);
    match said {
        // One sentence: Claude Code's "Error: Invalid API key · Please run /login" has an "Error:" the banner's own "stopped"
        // already says, and a dot between its two parts.
        Some(line) => format!("Claude Code stopped: {}", line.trim_start_matches("Error:").trim().replace(" · ", ". ")),
        None => format!("Claude Code stopped with code {}", exit["code"]),
    }
}

/// `folder`, unless it is gone, as a worktree Claude Code moved the session to is once it was removed: then `started`, the
/// folder the session started in. Claude Code goes on there too, as it drops a worktree that is gone and works in the
/// folder it starts in.
async fn still_there(folder: String, started: Option<String>) -> String {
    match started {
        Some(started) if started != folder && gone(&folder).await => started,
        _ => folder,
    }
}

/// Whether `folder` is no longer there: Wings refuses to run anything in it, as it isn't a folder.
async fn gone(folder: &str) -> bool {
    git::run(folder, &["rev-parse", "--show-toplevel"]).await.is_err_and(|error| error.ends_with("is not a folder"))
}

/// Moves the chat of start `run` to `folder`, where Claude Code moved its session into a worktree or back out of it: the
/// branch, pull request and changes are then that folder's, and the tab opens there again. Whether it moved.
pub(crate) fn move_to(run: u32, folder: String) -> bool {
    let (current, moved, home) = with(|c| {
        let (current, moved) = (c.run == run, c.run == run && c.cwd != folder);
        if moved {
            c.folder = basename(&folder).to_owned();
            c.cwd = folder.clone();
            c.branch = None;
            c.uncommitted = None;
        }
        (current, moved, c.home.is_some())
    });
    if moved {
        load_git(run, folder.clone());
        save_tab();
    }
    // The tab goes with it to the project that holds the folder, so its title's menu lists that worktree's tabs; also when
    // the chat was there already, as a tab saved before Wings could move it is still in the project it started in. A
    // project's own chat stays in its home.
    if current && !home {
        drop(host::move_tab(&folder));
    }
    moved
}

/// Asks Claude Code to draw what its mods show that changed. The lines that came while the page took the chat over are
/// heard before it can write (`link::go`): until then it all stays to be asked for.
fn ask_mods(run: u32) {
    for key in with(|c| if c.run == run && c.input.is_some() { c.session.mods.take_stale() } else { Vec::new() }) {
        write(move |c, n| crate::mods_view::request_for(c, &key, n));
    }
}

/// One line Claude Code printed, from the start `run`. The tab keeps the session's id once Claude Code names it.
pub(crate) fn hear(run: u32, line: &Value) {
    let heard = with(|c| {
        if c.run != run {
            return None;
        }
        c.session.now = host::now() as u64;
        let mut heard = c.session.hear(line);
        crate::findings_view::arrive(c, line);
        // A rewound conversation gives the message it went back before to the message box, to edit and send again.
        if let Some(said) = heard.restored.take() {
            c.draft = said;
            c.keep_steps();
        }
        // A cleared conversation takes what the page kept of it along: which folds were open, what was half answered.
        if heard.cleared {
            c.shown = PAGE;
            c.until = None;
            c.open_steps.clear();
            c.open_outputs.clear();
            c.drafts.clear();
            c.task = None;
        }
        let doing = c.session.activity();
        if doing != c.doing.0 {
            c.doing = (doing, host::now() as u64);
            // A mod that rewords the line under the conversation hears what it says now.
            if c.session.working {
                c.session.mods.redraw(crate::mods::SPINNER);
            }
        }
        Some(heard)
    });
    if line["subtype"] == "task_started" {
        crate::live_output::follow();
    }
    // A line of a run replaced since is heard for what it says of the plan and the transcript only.
    let Heard { named, ended, take_back_again, limit_changed, plan_used, usage_answered, files, renamed, alerts, toast_ms, notify_in, moved, .. } =
        heard.unwrap_or_else(|| Heard::of_line(line, host::now() as u64));
    if let Some(folder) = moved {
        move_to(run, folder);
    }
    if limit_changed {
        save_tab();
    }
    if limit_changed || ended {
        crate::limit_view::auto();
    }
    if named.is_some() {
        crate::auto_continue::load();
    }
    // Pictures in what was heard go to Wings once, as the page names them by id.
    images::flush();
    crate::subagent_relay::heard(line);
    // Claude Code says how much of the plan is used with its replies: Wings keeps it for the sidebar and the plan limit's
    // note, and asks Anthropic less.
    if plan_used || usage_answered {
        report_usage();
    }
    // Past the share you picked, the setting stops the turn as Stop does.
    if plan_used {
        let stopping = with(|c| {
            if c.run != run || !c.session.working {
                return false;
            }
            let account = c.accounts.iter().find(|account| account.current).and_then(|account| account.name.as_deref());
            let Some(at) = prefs::stop_percent(account) else {
                return false;
            };
            let Some((stop, said)) = crate::plan_limit::stop_for(&c.session.limits, &c.session.limit_stops, at) else {
                return false;
            };
            c.session.limit_stops.push(stop);
            c.session.say(Item::Notice(said));
            true
        });
        if stopping {
            stop();
        }
    }
    // What a mod shows that changed is asked for again, Claude Code's requests of the chat are answered, and a toast
    // goes once its time is up.
    ask_mods(run);
    crate::subagent_relay::settle();
    crate::pass::settle();
    // A pane Claude Code asked to show, as `/feedback` opens its pane, opens in Wings' sidebar.
    if let Some(pane) = with(|c| if c.run == run { c.session.mods.to_open.take() } else { None }) {
        crate::mod_pane::open(&pane);
    }
    // And a focus it asked for is taken, which settles the request.
    if let Some(pane) = with(|c| if c.run == run { c.session.mods.to_focus.take() } else { None }) {
        write(move |_, n| Some(crate::mods::pane_focus(Some(&pane), n)));
    }
    for (id, asked) in with(|c| if c.run == run { std::mem::take(&mut c.session.mods.asks) } else { Vec::new() }) {
        write(move |c, _| Some(crate::mods_view::answer_ask(c, &id, &asked)));
    }
    if let Some(shown) = toast_ms {
        task::spawn(async move {
            host::sleep(shown + 50).await;
            with(|c| c.session.mods.expire(host::now() as u64));
        });
    }
    // A notification a mod booked for later is raised when its time comes.
    if let Some(wait) = notify_in {
        task::spawn(async move {
            host::sleep((wait + 50).min(u64::from(u32::MAX)) as u32).await;
            let alerts = with(|c| {
                if c.run != run {
                    return Vec::new();
                }
                c.session.mods.due(host::now() as u64, host::focused());
                c.session.show_raised()
            });
            if !host::focused() {
                for (title, body) in alerts {
                    drop(host::notify_tab(&title, &body));
                }
            }
        });
    }
    // Only for what you'd miss: someone looking at this tab sees it happen.
    if !host::focused() {
        for (title, body) in alerts {
            drop(host::notify_tab(&title, &body));
        }
    }
    if named.is_some() {
        save_tab();
    }
    // The sidebar's Chats list reads sessions from their transcripts, which Claude Code has written by the end of a turn,
    // and by a rename.
    if ended || renamed {
        messages::tell(crate::SESSION_SAVED, &Value::Null);
    }
    // A subagent's hand-back is a line of the transcript that Claude Code may not print: the end of a turn reads the
    // newest entries for any it left, which show once.
    if ended {
        // First, so the refused message is out before anything else is sent.
        write_commands(move |c, _| if c.run == run { c.session.take_back().into_iter().collect() } else { Vec::new() });
        crate::coordinator::apply();
        crate::thread_mail::report();
        crate::thread_mail::drain();
        read_handbacks(run);
        read_title(run);
    }
    if take_back_again {
        task::spawn(async move {
            host::sleep(crate::refusal::TAKE_BACK_WAIT).await;
            // While another turn runs, its end asks.
            write_commands(move |c, _| if c.run == run && !c.session.working { c.session.take_back().into_iter().collect() } else { Vec::new() });
        });
    }
    // Files change in a turn, as each edit, command or subagent ends, and when the code is rewound.
    if files {
        if let Some(cwd) = with(|c| (c.run == run).then(|| c.cwd.clone())) {
            load_git(run, cwd);
        }
    }
    report_agent();
    crate::diff_view::fetch(run);
    crate::reattach::heard(run, line);
}

/// The entries `read_handbacks` reads: where a hand-back is, as a message or as a queued one.
const HANDBACK_KINDS: [&str; 2] = ["user", "attachment:queued_command"];
/// How many of the newest of them. The turn that ended is at most a few reports behind.
const HANDBACK_LAST: u32 = 100;

fn read_handbacks(run: u32) {
    let Some(id) = with(|c| c.session.id.clone().filter(|_| c.run == run)) else {
        return;
    };
    task::spawn(async move {
        if let Ok(entries) = host::transcript_cut(&id, &HANDBACK_KINDS, HANDBACK_LAST, HISTORY_CUT).await {
            with(|c| {
                if c.run == run {
                    c.session.hear_handbacks(entries.as_array().map(Vec::as_slice).unwrap_or_default());
                }
            });
        }
    });
}

/// The entries `read_title` reads, and how many of the newest.
const TITLE_KINDS: [&str; 2] = ["ai-title", "custom-title"];
const TITLE_LAST: u32 = 4;

/// The name Claude Code gave the session in its transcript, read at the end of each turn until the chat has one.
fn read_title(run: u32) {
    let Some(id) = with(|c| c.session.id.clone().filter(|_| c.run == run && c.session.title.is_none())) else {
        return;
    };
    task::spawn(async move {
        if let Ok(entries) = host::transcript_cut(&id, &TITLE_KINDS, TITLE_LAST, HISTORY_CUT).await {
            let named = with(|c| {
                c.run == run && {
                    c.session.hear_titles(entries.as_array().map(Vec::as_slice).unwrap_or_default());
                    c.session.title.is_some()
                }
            });
            if named {
                report_agent();
            }
        }
    });
}

/// Tells the sidebar's Agents again when the chat comes to the front, as you have now seen how its turn ended.
#[cfg(not(any(feature = "subagent", feature = "pane")))]
fn follow_focus() {
    host::on_focus(|_| {
        report_agent();
        crate::live_output::follow();
    });
}

/// Tells the sidebar's Agents what Claude does in this chat, when that changed: it needs you while a question of
/// Claude's or a call auto mode blocked waits, works while a turn runs, and is done once one ended while you were looking elsewhere. And the tabs of
/// its subagents how they stand.
pub(crate) fn report_agent() {
    let (agent, retitled) = with(|c| {
        let asking = c.session.cards(0, c.session.walk().end).find(|(_, ask)| ask.waits).map(|(_, ask)| ask.tool.clone());
        let card = match asking {
            Some(tool) => Some(format!("Asks to use {tool}")),
            None => crate::trust::asks(c).then(|| "Asks to trust this folder".to_owned()),
        };
        // A turn that ended with a question needs you too, but has no card, so other agents may still message it.
        let asking = card.is_some();
        // A call auto mode blocked needs you as a card does, but Claude doesn't wait on it, so other agents may still message it.
        let card = card.or_else(|| crate::blocked::needs(&c.session));
        // Once you have looked at the chat, how its turn ended is seen: done turns idle and a question asked in words
        // stops needing you, until the next turn.
        if c.session.working {
            c.seen = false;
        } else if host::focused() {
            c.seen = true;
        }
        let (state, summary) = match card {
            Some(card) => ("blocked", Some(card)),
            None if c.session.working => ("working", Some(c.doing.0.clone()).filter(|doing| !doing.is_empty())),
            // Claude Code's own summary of how the turn ended (`post_turn_summary`) says whether it needs you.
            None => {
                let ended = if c.session.walk().end == 0 || c.seen { "idle" } else { "done" };
                match c.session.naming.summary.as_ref().and_then(|summary| summary.state()) {
                    Some(("done", line)) => (ended, line),
                    Some(("blocked", line)) if c.seen => ("idle", line),
                    // A `waiting` summary outlives the turn (it stays until the next message): with no turn and nothing in
                    // the background running, as the view shows, it isn't `working`.
                    Some(("working", line)) if crate::tasks_view::busy(c) == 0 => (ended, line),
                    Some(said) => said,
                    None => (ended, None),
                }
            }
        };
        // The tab is named after the session too, as a terminal's tab shows what runs in it.
        let title = name(c);
        let retitled = (c.titled != title).then(|| {
            c.titled = title.clone();
            title.clone()
        });
        let agent = (state.to_owned(), title.unwrap_or_else(|| "Chat".into()), summary, asking);
        let mark = c.provider.as_deref().and_then(crate::agents::icon_name);
        let told = (c.session.id.clone(), c.accounts.iter().find(|account| account.current).map(|account| account.name.clone()), mark);
        let agent = (c.agent.as_ref() != Some(&agent) || c.told != told).then(|| {
            c.agent = Some(agent.clone());
            c.told = told.clone();
            (agent, told)
        });
        (agent, retitled)
    });
    if let Some(((state, name, summary, asking), (session, account, mark))) = agent {
        let account = account.as_ref().map(Option::as_deref);
        let opener = with(|c| c.opener.clone());
        let report = host::AgentReport { state: &state, name: &name, summary: summary.as_deref(), asking, session: session.as_deref(), account, mark, opener: opener.as_deref() };
        drop(host::set_agent_report(Some(report)));
        crate::thread_mail::sync();
        crate::thread_mail::ring_ask();
    }
    if let Some(title) = retitled {
        drop(host::set_tab_title(title.as_deref()));
    }
    crate::subagent_relay::sync();
    crate::mod_pane::sync();
}

/// The session's name: the one Claude Code says (`/rename`), else the first line of your first message, cut short. None
/// before you have said anything.
pub fn name(c: &Chat) -> Option<String> {
    if let Some(title) = &c.session.title {
        return Some(truncate(title, 60));
    }
    c.session
        .items
        .iter()
        .find_map(|item| match item {
            Item::User(said) | Item::UserImages(said, _) => Some(truncate(said.lines().next().unwrap_or_default().trim(), 60)),
            _ => None,
        })
        .filter(|name| !name.is_empty())
}

/// Writes what `make` makes of the chat and the next request number, while Claude Code runs. A session of a provider that
/// answers the contract's calls itself takes none of Claude Code's lines, so it gets nothing, and no error either.
/// `write` for what a provider answers: the commands to write, nothing when there are none.
pub(crate) fn write_commands(make: impl FnOnce(&mut Chat, u32) -> Vec<session::Command>) {
    write(|c, n| lines(make(c, n)));
}

/// The line that sends `message` as yours, or queues it while Claude works. A send starts the status line's time over: it
/// counts from here, not from the end of the turn before.
pub(crate) fn say(c: &mut Chat, message: Outgoing, n: u32) -> Option<String> {
    let id = WriteId { stamp: host::now() as u64, n };
    let sends = !c.session.working;
    let line = lines(c.session.provider().say(message, id));
    if sends {
        c.doing = (c.session.activity(), id.stamp);
    }
    line
}

pub(crate) fn write(make: impl FnOnce(&mut Chat, u32) -> Option<String>) {
    let written = with(|c| {
        let input = c.input.clone().filter(|input| input.session().is_none())?;
        c.requests += 1;
        let n = c.requests;
        Some((input, make(c, n)?))
    });
    let Some((input, line)) = written else {
        return;
    };
    task::spawn(async move {
        if let Err(error) = input.write(&line).await {
            with(|c| c.session.say(Item::Error(format!("Claude Code didn't get that: {error}"))));
        }
    });
    // An answer or a queued message is the page's own to know: kept with Claude Code for the page after an update.
    crate::reattach::sync();
}

/// The request that has Claude Code look for skills on disk again (`/help`). Its answer lists only skills: the whole list
/// comes as `commands_changed` before it, when it changed.
pub const RELOAD_SKILLS: &str = "reload-skills";

/// One of the chat's own commands, and what follows its name, owned.
fn own(found: &crate::builtin::Found) -> Option<(crate::builtin::Local, String)> {
    match found {
        crate::builtin::Found::Own(local, rest) => Some((*local, (*rest).to_owned())),
        _ => None,
    }
}

/// Opens the view a built-in command names, and gives the request lines that fill it, which only read.
fn open_builtin(c: &mut Chat, local: crate::builtin::Local) -> String {
    use crate::builtin::Local;
    match local {
        Local::Panel(panel) => show_panel(c, panel),
        Local::Dialog(show) => {
            c.plugins = Some(plugins::Dialog::new(show));
            crate::plugins_view::read_blocks(c);
            c.session.plugins.ask()
        }
        Local::Setup(which) => c.session.setup.open(which),
        Local::Skills => c.session.skills.open(),
        // The rest open no view of these.
        _ => String::new(),
    }
}

/// Sends the draft as your message, or queues it while Claude works. A `/name` the chat answers itself, or one Claude Code
/// runs only in its terminal, isn't sent (`builtin.rs`).
pub fn send() {
    use crate::builtin::Local;
    // Whatever goes out answers the suggestion, so the emptied box doesn't offer it again.
    with(|c| {
        if !c.draft.trim().is_empty() || !c.images.is_empty() {
            c.session.suggestion = None;
            // The first message of a chat makes its agent the one the next new chat starts with.
            if crate::agents::fresh(c) {
                crate::agents::remember(c);
            }
        }
    });
    let found = with(|c| c.images.is_empty().then(|| crate::builtin::recognize(&c.draft, &c.session.commands).map(|found| (crate::builtin::note(&found), own(&found)))).flatten());
    match found {
        // A command it can't run as typed, or one only Claude Code's terminal runs: the chat says so, and sends nothing.
        Some((Some(said), _)) => {
            return with(|c| {
                c.draft.clear();
                composer::forget();
                c.session.say(Item::Notice(said));
            });
        }
        // /exit ends the session, as in Claude Code: the tab closes, and the Claude Code it runs stops with it.
        Some((None, Some((Local::Exit, _)))) => {
            drop(host::close_tab());
            return;
        }
        // /restart starts Claude Code again on this conversation: `claude -p` has no /restart of its own.
        Some((None, Some((Local::Restart, _)))) => {
            composer::forget();
            return fork_view::restart();
        }
        // /login can't run in Claude Code here (it isn't available in stream-json mode): the chat signs in itself.
        Some((None, Some((Local::Login, _)))) => {
            with(|c| c.draft.clear());
            composer::forget();
            return crate::signin::start();
        }
        // A bare /model, /rewind, /tasks and the rest open the chat's own screen for it (`screens.rs`), which asks nothing of Claude Code.
        Some((None, Some((Local::Screen(screen), _)))) => {
            with(|c| c.draft.clear());
            return crate::screens::open(screen);
        }
        // /add-dir starts Claude Code again with the folder, and isn't sent as a message.
        Some((None, Some((Local::AddDir, path)))) => return fork_view::add_dir(fork::unquoted(&path).to_owned()),
        // /cd starts Claude Code again in the folder, on the same session: `claude -p` answers it "isn't available".
        Some((None, Some((Local::Cd, path)))) => return fork_view::cd(fork::unquoted(&path).to_owned()),
        // A bare /subtask has nothing to hand over.
        Some((None, Some((Local::Subtask, task))) ) if task.is_empty() => {
            return with(|c| {
                c.draft.clear();
                composer::forget();
                c.session.say(Item::Notice("Say what to hand over: /subtask <task>".to_owned()));
            });
        }
        // /diff opens the diff viewer on what changed in the folder.
        Some((None, Some((Local::Diff, _)))) => {
            with(|c| c.draft.clear());
            return review_changes();
        }
        Some((None, Some((Local::Open(url), _)))) => {
            with(|c| c.draft.clear());
            return host::open_url(url);
        }
        // /help lists every command, and asks Claude Code to look for skills on disk again. Claude Code sends the whole list again first when it changed.
        Some((None, Some((Local::Help, query)))) => {
            with(|c| {
                c.help = Some(query);
                c.draft.clear();
            });
            return write(|_, _| Some(session::ask(RELOAD_SKILLS, session::Request::ReloadSkills)));
        }
        _ => {}
    }
    // A thread its project chat stopped goes on with what you send.
    let stopped = with(|c| (c.thread_stopped && c.input.is_none() && c.images.is_empty() && !c.draft.trim().is_empty()).then(|| std::mem::take(&mut c.draft).trim().to_owned()));
    if let Some(text) = stopped {
        composer::forget();
        return go_on_with(text, false);
    }
    // With Worktree on, the first message makes the worktree and starts Claude Code there, which then sends it.
    if crate::worktree::intercept() {
        return;
    }
    // A mentioned terminal's output is read first, and the message goes with it once it is.
    if crate::terminals::read_first(&with(|c| c.draft.trim().to_owned()), send) {
        return;
    }
    if with(hold) {
        return;
    }
    act(Action::Send);
}

/// Keeps the draft for once the agent runs, while it is still starting. Whether it did.
fn hold(c: &mut Chat) -> bool {
    let typed = !c.draft.trim().is_empty() || !c.images.is_empty() || !c.review.is_empty();
    c.send_due = c.state == State::Starting && c.input.is_none() && typed;
    c.send_due
}

/// Sends the draft and its pictures to the session of a provider that answers the contract's calls itself. Its provider
/// writes them to its program as one line too, under the same `WRITE_MAX`, so a draft past it stays in the box and says why.
fn send_to_session(input: &crate::link::Input) {
    let agent = crate::link::agent_name(input.session().map(|(provider, _)| provider));
    let sent = with(|c| {
        let text = crate::review::message(c.draft.trim(), &c.review);
        // The text escaped in JSON, the pictures' base64, and room for the request around them.
        let pictures: usize = c.images.iter().map(|(media_type, data)| media_type.len() + data.len() + 64).sum();
        if serde_json::to_string(&text).map_or(0, |escaped| escaped.len()) + pictures + 1024 > WRITE_MAX {
            c.image_note = Some(format!("The message is bigger than the 8 MB {agent} takes. Take something out and send it again."));
            return None;
        }
        c.review.clear();
        c.draft.clear();
        c.image_note = None;
        // Wings keeps each picture under its id since it was pasted, so the message's item shows it by that id.
        let pictures: Vec<Value> = std::mem::take(&mut c.images).into_iter().map(|(media_type, data)| json!({ "id": crate::images::id(&data), "media_type": media_type, "data": data })).collect();
        Some((text, pictures))
    });
    let Some((text, pictures)) = sent else { return };
    composer::forget();
    if !text.trim().is_empty() || !pictures.is_empty() {
        let delivery = if with(|c| c.session.working) { "steer" } else { "queue" };
        call_session(input, "send", json!({ "text": text, "files": [], "pictures": pictures, "delivery": delivery }));
    }
    report_agent();
}

/// Sends the draft to Claude Code as your message, or queues it while Claude works.
fn send_to_claude() {
    use crate::builtin::{Found, Local};
    let had_review = with(|c| !c.review.is_empty());
    write(|c, n| {
        let text = c.draft.trim().to_owned();
        if text.is_empty() && c.images.is_empty() && c.review.is_empty() {
            return None;
        }
        // The built-in commands that open a view here aren't sent as a message, not even queued.
        if c.images.is_empty() {
            match crate::builtin::recognize(&text, &c.session.commands) {
                // /remote-control turns Remote Control on, or off when it is on, as in Claude Code.
                Some(Found::Own(Local::RemoteControl, name)) => {
                    let name = (!name.is_empty()).then(|| name.to_owned());
                    c.draft.clear();
                    return Some(remote_line(c, name.as_deref()));
                }
                // /usage, /plugins and the rest of `builtin::TABLE` that open a view open it here.
                Some(Found::Own(local @ (Local::Panel(_) | Local::Dialog(_) | Local::Setup(_) | Local::Skills), _)) => {
                    c.draft.clear();
                    return Some(open_builtin(c, local));
                }
                _ => {}
            }
            // `!command` runs in the chat's folder, as in a terminal, and Claude reads what it printed with your next message.
            if let Some(command) = crate::shell::command(&text) {
                c.draft.clear();
                composer::forget();
                return Some(session::shell(command));
            }
            // /status, /export and /btw open a dialog, and /plan sets the mode and sends its task, all in this one write.
            if let Some(line) = c.session.typed_command(&text, host::now() as u64, n) {
                c.draft.clear();
                c.doing = (c.session.activity(), host::now() as u64);
                return Some(line);
            }
        }
        if write_size(c, &c.images) > WRITE_MAX {
            c.image_note = Some(format!("The message is {TOO_BIG}. Take something out and send it again."));
            return None;
        }
        c.draft.clear();
        composer::forget();
        // Sent while reading an older part, the conversation goes to the newest, where the message shows.
        if c.until.is_some() {
            crate::view::show_latest(c);
        }
        let images = std::mem::take(&mut c.images);
        c.image_note = None;
        let relayed = std::mem::take(&mut c.relaying);
        // The comments left in the diff viewer go with this message, once.
        let text = crate::review::message(&text, &std::mem::take(&mut c.review));
        // A line range goes in the form Claude Code reads, and a mentioned terminal gets its note.
        let text = crate::terminals::attach(&mentions::normalize(&text));
        say(c, Outgoing { text, images, relayed }, n)
    });
    images::flush();
    report_agent();
    // The comments the message took are not kept for the next one.
    if had_review {
        with(|c| c.review_note = None);
        save_tab();
    }
}

/// A message another agent sent this chat through Wings' `send_to_agent`: it goes in the message box, and with `submit`,
/// which only your "Let agents message each other" gives, it is sent as yours would be, or queued while Claude works.
/// Whether it was sent, or why the chat won't take it.
pub(crate) fn take_agent_message(text: &str, submit: bool) -> Result<bool, String> {
    // Only what you type runs as a shell command: another agent's text is never one.
    if submit && crate::shell::command(text).is_some() {
        return Err("A message that starts with ! runs as a shell command, which only the person at the keyboard may start".to_owned());
    }
    with(|c| {
        if c.input.is_none() {
            return Err("Claude Code isn't running in this chat, so it can't take a message now".to_owned());
        }
        // What you started typing stays yours, as in a terminal's prompt.
        if !c.draft.trim().is_empty() || !c.images.is_empty() {
            return Err("Someone typed into this chat's message box and hasn't sent it. Wings won't type over it.".to_owned());
        }
        c.draft = text.to_owned();
        Ok(())
    })?;
    if submit {
        // Sent as another agent's text, not as yours: Claude Code is told it isn't what you typed.
        with(|c| c.relaying = true);
        send();
        with(|c| c.relaying = false);
    }
    Ok(submit)
}

/// Shows the picture `id` large, in a dialog.
pub fn show_picture(id: &str) {
    // A subagent in Wings' sidebar would show it the sidebar's width: the chat it follows shows it over its own page.
    if let Some(session) = crate::subagent_tab::with(|tab| tab.session.clone()).filter(|session| !session.is_empty() && crate::subagent_tab::with(|tab| tab.sidebar) == Some(true)) {
        drop(wings_plugin::pages::tell(&crate::subagents::chat_page(&session), &serde_json::json!({ "kind": "picture", "id": id }), false));
        return;
    }
    with(|c| c.picture = Some(id.to_owned()));
}

pub fn close_picture() {
    with(|c| c.picture = None);
}

/// The most one write to Claude Code takes: Wings' `processWrite` refuses more than 8 MB
/// (`LINE_LIMIT` in `crates/wings-plugins/src/process.rs`). A message is written as one line, its text escaped in JSON and
/// each picture in base64, so this counts that line, not what was pasted.
pub const WRITE_MAX: usize = 8 * 1024 * 1024;

/// What the message box says when a paste or a send would pass `WRITE_MAX`.
const TOO_BIG: &str = "bigger than the 8 MB Claude Code takes";

/// How many bytes the message box's draft writes with `images`: its text, any review comments that go with it, and the pictures.
pub(crate) fn write_size(c: &Chat, images: &[(String, String)]) -> usize {
    session::Session::write_size(&crate::review::message(c.draft.trim(), &c.review), images)
}

/// The most bytes of text a paste may leave the message box holding: `WRITE_MAX` less the pictures and room for the rest of
/// the line. It is worked out at each draw, so it counts the pictures' lengths instead of encoding them, and leaves out the
/// text's escaping in JSON: the send still checks the whole line.
pub fn paste_limit(c: &Chat) -> usize {
    let pictures: usize = c.images.iter().map(|(media_type, data)| media_type.len() + data.len() + 64).sum();
    WRITE_MAX.saturating_sub(pictures + 4096)
}

/// A paste the message box didn't put in, as it would have gone past `paste_limit`.
pub fn paste_refused(_: &Value) {
    with(|c| {
        let agent = c.input.as_ref().and_then(|input| input.session()).map_or_else(|| "Claude Code".to_owned(), |(provider, _)| crate::link::agent_name(Some(provider)));
        c.image_note = Some(format!("That paste would make the message bigger than the 8 MB {agent} takes."));
    });
}

/// Adds a picture pasted into the message box, unless the message would be too big to send with it.
pub fn add_image(media_type: &str, data: &str) {
    if !media_type.is_empty() && !data.is_empty() {
        let mut with_it = with(|c| c.images.clone());
        with_it.push((media_type.to_owned(), data.to_owned()));
        if with(|c| write_size(c, &with_it)) > WRITE_MAX {
            return with(|c| c.image_note = Some(format!("This picture would make the message {TOO_BIG}. Send what's here first.")));
        }
        // Wings keeps it now, so the message box shows it before it is sent.
        images::keep(data);
        images::flush();
        with(|c| {
            c.images.push((media_type.to_owned(), data.to_owned()));
            c.image_note = None;
        });
    }
}

/// A paste of a picture, as the message box's `onPasteImage` hands it: `{ mediaType, data }`, or `{ error }` for one
/// Wings can't send, which the box then says.
pub fn paste_image(event: &Value) {
    match event["error"].as_str() {
        Some(why) => with(|c| c.image_note = Some(why.to_owned())),
        None => add_image(event["mediaType"].as_str().unwrap_or_default(), event["data"].as_str().unwrap_or_default()),
    }
}

/// Adds the pictures you picked, and says in the message box which files couldn't be.
pub fn add_picked(picked: Vec<Result<(String, String), String>>) {
    let mut refused = Vec::new();
    for file in picked {
        match file {
            Ok((media_type, data)) => add_image(&media_type, &data),
            Err(why) => refused.push(why),
        }
    }
    if let Some(first) = refused.first() {
        let note = match refused.len() {
            1 => first.clone(),
            n => format!("{first} (and {} more)", n - 1),
        };
        with(|c| c.image_note = Some(note));
    }
}

/// Adds the pictures you pick in the system's file picker, as pasted ones are. Wings opens it only on your click.
pub fn attach() {
    let picked = host::pick_images(true);
    task::spawn(async move {
        match picked.await {
            Ok(picked) => add_picked(picked),
            Err(error) => with(|c| c.session.say(Item::Error(format!("Couldn't attach pictures: {error}")))),
        }
    });
}

/// Takes the `index`th pasted picture out of the message.
pub fn remove_image(index: usize) {
    with(|c| {
        if index < c.images.len() {
            c.images.remove(index);
        }
    });
}

/// Takes the `index`th review comment off the message.
pub fn remove_review(index: usize) {
    with(|c| {
        if index < c.review.len() {
            c.review.remove(index);
        }
        c.review_note = None;
    });
    save_tab();
}

/// Takes every review comment off the message.
pub fn clear_review() {
    with(|c| {
        c.review.clear();
        c.review_note = None;
    });
    save_tab();
}

/// A comment, or one taken back, that the diff viewer sent for a chat: kept when it is for this one.
fn review_comment(data: &Value) {
    if data["chat"].as_str() != Some(crate::review::key().as_str()) {
        return;
    }
    let applied = with(|c| {
        let applied = crate::review::apply(&mut c.review, data);
        match applied {
            crate::review::Applied::Full => c.review_note = Some(crate::review::FULL.to_owned()),
            crate::review::Applied::Changed => c.review_note = None,
            crate::review::Applied::Nothing => {}
        }
        applied
    });
    if applied.changed() {
        save_tab();
    }
}

/// Takes a queued message back.
pub fn unqueue(uuid: &str) {
    write_commands(|c, n| c.session.provider().unqueue(uuid, n));
}

/// Has Claude read a queued message at its next step instead of after the turn.
pub fn send_now(uuid: &str) {
    write_commands(|c, n| c.session.provider().send_now(uuid, host::now() as u64, n));
}

/// Changes what you have picked or typed on the card for `request`.
pub fn edit(request: &str, change: impl FnOnce(&mut Draft)) {
    with(|c| change(c.drafts.entry(request.to_owned()).or_default()));
}

/// Allows what Claude asked to do, once or, with `always`, for the rules Claude Code suggested too.
pub fn allow(request: &str, always: bool) {
    act(Action::Allow { request, always });
}

/// Opens the proposed text of the card for `request` as a field to change, filled with Claude's, or closes it and puts
/// Claude's back.
pub fn edit_proposal(request: &str, on: bool) {
    with(|c| {
        let proposed = on.then(|| c.session.proposal(request)).flatten();
        c.drafts.entry(request.to_owned()).or_default().edit = proposed;
    });
}

/// Keeps what you typed in the proposed text's field.
pub fn edit_proposal_text(request: &str, said: String) {
    with(|c| {
        if let Some(edit) = c.drafts.get_mut(request).and_then(|draft| draft.edit.as_mut()) {
            *edit = said;
        }
    });
}

/// Denies it, with the words you wrote for Claude.
pub fn deny(request: &str) {
    act(Action::Deny { request });
}

/// Answers the questions Claude asked with what you picked and typed.
pub fn submit(request: &str) {
    act(Action::Submit { request });
}

/// Declines to answer the questions.
pub fn skip(request: &str) {
    act(Action::Skip { request });
}

/// Approves the plan and goes on in `mode`.
pub fn approve_plan(request: &str, mode: &str) {
    act(Action::ApprovePlan { request, mode });
}

/// Sends the plan back, with what you want changed.
pub fn keep_planning(request: &str) {
    act(Action::KeepPlanning { request });
}

/// Passes on to Wings the limits Claude Code last reported to this chat, for the account it runs under, once the chat
/// knows it.
fn report_usage() {
    let Some((account, limits)) = with(|c| Some((c.accounts.iter().find(|account| account.current)?.name.clone(), c.session.limits.clone()))) else {
        return;
    };
    let window = |label: &str| limits.iter().find(|(shown, ..)| *shown == label).map(|(_, used, resets)| (*used as f64, resets.map(|ms| ms / 1000.0)));
    drop(host::report_usage(account.as_deref(), window("5h"), window("week")));
}

/// Asks Claude to stop the turn it is on.
pub fn stop() {
    act(Action::Interrupt);
}

/// Opens the Chat page in Wings Settings, where the defaults for every chat are.
pub fn open_settings() {
    drop(host::open_settings());
}

/// Switches to a model, from the Model group of the menu in the message box, keeping the effort where it takes it.
pub fn pick_model(model: &str) {
    act(Action::SetModel(model));
}

/// Reads the models again as the model menu opens: from the agent that runs, and, once a newer Claude Code is installed, by
/// moving a quiet chat to it (`claude_version::check`).
pub fn refresh_models() {
    let (run, provider) = with(|c| (c.run, c.provider.clone()));
    if let Some(provider) = provider {
        return crate::agents::load_models(run, provider);
    }
    write(|_, _| Some(session::read_models()));
    crate::claude_version::check();
}

/// Switches this chat's session to `model`, kept for the session alone: a project's model for its project chats leaves the
/// account's pick for its other chats as it is.
pub(crate) fn switch_model(model: &str) {
    write_commands(|c, n| c.session.provider().pick_model(model, n));
    if let Some(id) = with(|c| c.session.id.clone()) {
        prefs::keep_session_choice(&id, "model", model);
    }
}

/// Sets how hard Claude thinks, from the Effort group of the model menu.
pub fn pick_effort(effort: &str) {
    act(Action::SetEffort(effort));
}

/// A pick made while Claude Code starts reaches nothing: it is sent as it runs (`restore_choice`).
fn restore_once_running() {
    with(|c| c.choice_due |= c.input.is_none());
}

/// Keeps what you picked for the chat's account, for the next new chat under it, and for the chat's own session, for when
/// it opens again.
fn keep_choice(key: &str, value: &str) {
    if let Some(id) = with(|c| c.session.id.clone()) {
        prefs::keep_session_choice(&id, key, value);
    }
    if let Some(account) = with(|c| current_account(c)) {
        prefs::keep_choice(account.as_deref(), key, value);
    }
}

/// Switches the output style for this session, from its menu in the message box.
pub fn pick_style(name: &str) {
    write(|c, n| c.session.options.set_style(name, n));
}

/// Turns fast mode on or off for this session, from its button in the message box.
pub fn toggle_fast() {
    write(|c, n| {
        let on = !c.session.options.fast;
        c.session.options.set_fast(on, n)
    });
}

/// Starts the chat over as the agent `name` (`--agent`), from the picker before the first message, or as Claude Code itself
/// for an empty `name`. Claude Code takes an agent only as it starts, so this restarts it: a chat with a conversation in it
/// has no picker, and what is said here is never lost.
pub fn pick_agent(name: &str) {
    let picked = with(|c| {
        let listed = name.is_empty() || c.session.options.agent_types.iter().any(|(known, _)| known == name);
        let empty = c.session.walk().end == 0 && !c.session.working;
        (listed && empty).then(|| c.agent_type = Some(name.to_owned()).filter(|name| !name.is_empty()))
    });
    if picked.is_some() {
        launch(None);
    }
}

/// Turns ultracode on or off for this session, from its switch next to the model and effort menu.
pub fn toggle_ultracode() {
    write(|c, n| {
        let on = !c.session.options.ultracode;
        c.session.options.set_ultracode(on, n)
    });
}

pub fn pick_mode(mode: &str) {
    act(Action::SetMode(mode));
}

/// Shift-Tab: the next permission mode, as the mode menu lists them.
pub fn cycle_mode() {
    if let Some(next) = with(|c| c.session.mode.as_deref().map(composer::next_mode)) {
        pick_mode(next);
    }
}

pub fn close_skills() {
    with(|c| c.session.skills.open = false);
}

pub fn search_skills(query: &str) {
    with(|c| c.session.skills.query = query.to_owned());
}

/// Escape: closes the dialog or sheet that is open, else stops the turn while Claude works.
pub fn escape() {
    let (dialog, working) = with(|c| {
        let open = c.help.is_some() || c.panel.is_some() || c.plugins.is_some() || c.task.is_some() || c.session.rewind.is_some() || c.session.setup.open.is_some() || c.session.skills.open;
        (open, c.session.working)
    });
    match composer::escape(dialog, working) {
        Escape::Close => with(|c| {
            // The one opened last is on top: the setup dialog's form, then the dialogs over the chat.
            let _ = c.help.take().is_some() || std::mem::take(&mut c.session.skills.open) || c.session.setup.form.take().is_some() || c.session.setup.open.take().is_some() || c.session.rewind.take().is_some() || c.task.take().is_some() || c.plugins.take().is_some() || c.panel.take().is_some();
        }),
        Escape::Stop => stop(),
        Escape::Nothing => {}
    }
}

/// Up while messages wait in the queue: all of them come back into the box, joined by a blank line and ahead of what is
/// there, with their pictures, to edit and send again, as Claude Code's Up does. Claude Code is told to cancel each. False
/// when none waits, and Up recalls a prompt instead.
pub fn take_queued() -> bool {
    let lines = with(|c| {
        if c.session.queued.is_empty() {
            return None;
        }
        let queued = std::mem::take(&mut c.session.queued);
        let mut texts: Vec<String> = queued.iter().map(|queued| queued.text.clone()).filter(|text| !text.is_empty()).collect();
        if !c.draft.trim().is_empty() {
            texts.push(std::mem::take(&mut c.draft));
        }
        c.draft = texts.join("\n\n");
        let mut lines = String::new();
        for message in queued {
            c.requests += 1;
            lines.push_str(&session::cancel(&message.uuid, c.requests));
            c.images.extend(message.images);
        }
        Some(lines)
    });
    let Some(lines) = lines else {
        return false;
    };
    write(move |_, _| Some(lines));
    true
}

/// Up from the first line: the prompt you sent before the one in the box, the newest first. What you had typed comes back
/// with Down.
pub fn recall_older() {
    with(|c| {
        if let Some(said) = composer::older(&c.draft, &composer::prompts(c.session.rows_in(..).map(|(_, row)| row))) {
            c.draft = said;
        }
    });
}

/// Down from the last line: the next prompt, and after the newest what you had typed.
pub fn recall_newer() {
    with(|c| {
        if let Some(said) = composer::newer(&composer::prompts(c.session.rows_in(..).map(|(_, row)| row))) {
            c.draft = said;
        }
    });
}

/// Adds `text`, which another tab of the plugin sent (the artifact's "Ask Claude"), to the message box after what is typed there,
/// unsent.
pub fn append_draft(text: &str) {
    with(|c| {
        c.draft = match c.draft.trim_end() {
            "" => text.to_owned(),
            typed => format!("{typed}\n\n{text}"),
        }
    });
}

/// Adds `selected`, words you selected in the conversation, to the message box as a quote, ahead of what you write under it.
pub fn quote(selected: &str) {
    with(|c| c.draft = composer::quoted(&c.draft, selected));
}

/// Asks Claude Code a side question that is `selected`, as `/btw` does, answered apart from the conversation.
pub fn side_question(selected: &str) {
    let asked = selected.trim().to_owned();
    if !asked.is_empty() {
        write(move |c, n| c.session.typed_command(&format!("/btw {asked}"), host::now() as u64, n));
    }
}

/// Puts the command in the message box, to add what it takes.
/// A built-in that opens a view (`/mcp`) opens it, as Enter on the typed name does: an Enter that reached the list drawn
/// for `/mc` before the page showed `/mcp` otherwise only filled `/mcp ` in.
pub fn insert_command(name: &str) {
    let opens = with(|c| {
        let opens = crate::builtin::runs_bare(name, &c.session.commands);
        c.draft = if opens { format!("/{name}") } else { format!("/{name} ") };
        opens
    });
    if opens {
        send();
    }
}

/// The commands whose name holds what the draft has after its `/`, while that is one word: Claude Code's, and the ones the
/// chat answers itself that it doesn't list.
pub fn command_matches(c: &Chat) -> Vec<SlashCommand> {
    let Some(typed) = c.draft.strip_prefix('/').filter(|typed| !typed.contains(char::is_whitespace)) else {
        return Vec::new();
    };
    // Typed out in full, the command is ready: a list over it would take the Enter that opens its view.
    if crate::builtin::runs_bare(typed, &c.session.commands) {
        return Vec::new();
    }
    commands::menu(&c.session.commands, typed)
}

/// The commands the `/word` partway through the draft completes (`commands::mid_menu`), with where the word starts.
pub fn mid_matches(c: &Chat) -> Option<(usize, Vec<SlashCommand>)> {
    let (start, query) = commands::mid_active(&c.draft)?;
    Some((start, commands::mid_menu(&c.session.commands, query, c.slash_all)))
}

/// Whether Tab means something in a mid-message `/word`: it inserts a match, or on a bare `/` lists every command.
pub fn takes_tab(c: &Chat) -> bool {
    commands::mid_active(&c.draft).is_some_and(|(_, query)| query.is_empty() && !c.slash_all || mid_matches(c).is_some_and(|(_, found)| !found.is_empty()))
}

/// Replaces the `/word` partway through the draft with the command's full name. It only writes the text: only a command
/// that starts the message runs.
pub fn insert_mid_command(name: &str) {
    with(|c| {
        if let Some((start, _)) = commands::mid_active(&c.draft) {
            c.draft = format!("{}/{name} ", &c.draft[..start]);
            c.slash_all = false;
        }
    });
}

/// Tab: in a mid-message `/word` it inserts the top match, and on a bare `/` lists every
/// command; anywhere else it takes the suggested next message.
pub fn tab() {
    let name = with(|c| {
        if !takes_tab(c) {
            return Err(false);
        }
        match mid_matches(c) {
            Some((_, found)) if !found.is_empty() => Ok(found[0].name.clone()),
            _ => Err(true),
        }
    });
    match name {
        Ok(name) => insert_mid_command(&name),
        Err(true) => with(|c| c.slash_all = true),
        Err(false) => accept_suggestion(),
    }
}

/// The files that match the `@word` the draft ends in, with where the word starts. None while a slash command is being
/// typed: that menu wins.
pub fn mention_matches(c: &Chat) -> Option<(usize, Vec<&str>)> {
    if c.draft.starts_with('/') {
        return None;
    }
    let (start, query) = mentions::active(&c.draft)?;
    let found = c.files.matches(query);
    (!found.is_empty()).then_some((start, found))
}

/// The open terminal panes that match the `@word` the draft ends in.
pub fn terminal_matches(c: &Chat) -> Vec<crate::terminals::Pane> {
    match mentions::active(&c.draft) {
        Some((_, query)) if !c.draft.starts_with('/') => crate::terminals::matching(query),
        _ => Vec::new(),
    }
}

/// The issues that match the `#word` the draft ends in, with where the word starts. None while a slash command is being
/// typed (that menu wins), or when the word matches none.
pub fn issue_matches(c: &Chat) -> Option<(usize, Vec<&issues::Entry>)> {
    if c.draft.starts_with('/') {
        return None;
    }
    let (start, query) = issues::active(&c.draft)?;
    let found = c.issues.matches(query);
    (!found.is_empty()).then_some((start, found))
}

/// Replaces the `#word` the draft ends in with the issue's key or number.
pub fn insert_issue(id: &str) {
    with(|c| {
        if let Some((start, _)) = issues::active(&c.draft) {
            c.draft = issues::insert(&c.draft, start, id);
        }
    });
}

/// Replaces the `@word` the draft ends in with a mention of `path`.
pub fn insert_mention(path: &str) {
    with(|c| {
        if let Some((start, _)) = mentions::active(&c.draft) {
            c.draft = mentions::insert(&c.draft, start, path);
        }
    });
}

/// Whether Claude Code is doing something in this chat that starting another one in its tab would cut off: a turn, messages
/// waiting for it, or a background task or subagent. A new chat, a resume or a fork then opens in a new tab beside this one,
/// and this one keeps running.
pub fn in_use(c: &Chat) -> bool {
    c.state == State::Running
        && (c.session.working || !c.session.queued.is_empty() || c.session.tasks.iter().any(crate::session::Task::active) || c.session.helper_calls().any(|tool| c.session.runs(tool)))
}

/// The args of a chat opened beside this one, in its folder and with its program, and `more`.
fn beside(c: &Chat, more: Value) -> Value {
    let mut args = json!({ "cwd": c.cwd, "program": c.program });
    if let (Some(args), Value::Object(more)) = (args.as_object_mut(), more) {
        args.extend(more);
    }
    args
}

/// Opens a chat with `args` in a new tab right after this one. Always a new tab: another chat of the same folder has the same
/// args, and opening by them would show that one.
pub(crate) fn open_beside(args: &Value) {
    drop(host::open_new_tab_beside("chat", args));
}

/// A new chat in this chat's folder, always in a new tab right after this one, which keeps running: the pane's + menu.
pub fn side_chat() {
    let args = with(|c| {
        let mut args = beside(c, json!({ "account": picked_json(&c.picked) }));
        if let Some(target) = crate::agents::default_provider() {
            args["provider"] = target.into();
        }
        args
    });
    open_beside(&args);
}

/// A new chat with the agent a chat starts with (`agents::default_provider`): here, or, while this one is in use, in a new tab
/// beside it under the account you picked here. The header's +, the menus, the shortcut.
pub fn new_chat() {
    new_chat_with(None);
}

/// A new chat that runs `provider` (`<plugin>/<id>`), or the default agent when none is named, in this chat's place, or in a new
/// tab beside it while it is in use. A project's chat makes another project chat of its home instead, in a tab of its own.
pub fn new_chat_with(provider: Option<&str>) {
    if let Some(home) = with(|c| c.home.clone()) {
        return open_beside(&crate::threads::chat_args(&home, &crate::threads::new_chat_id(host::now() as u64)));
    }
    start_chat(provider);
}

/// `new_chat_with` for a chat of any kind: a project's chat starts a new session in its own place too.
fn start_chat(provider: Option<&str>) {
    let target = provider.map(str::to_owned).or_else(crate::agents::default_provider);
    let beside = with(|c| {
        if in_use(c) {
            let mut args = beside(c, json!({ "account": picked_json(&c.picked) }));
            if let Some(target) = &target {
                args["provider"] = target.clone().into();
            }
            return Some(args);
        }
        c.dirs.clear();
        c.forked_from = None;
        let target = target.clone().filter(|provider| provider != crate::link::PROVIDER);
        if c.provider != target {
            c.agent_type = None;
        }
        c.provider = target;
        None
    });
    match beside {
        Some(args) => open_beside(&args),
        None => launch(None),
    }
}

/// What a project's chat is called as it starts. Its Remote Control name (`remote_name`): the project's name, then the
/// thread's title or the project chat's own, once it has one. And for a thread, its title, which its session takes.
async fn project_names() -> Option<String> {
    let (home, thread) = with(|c| match (&c.home, &c.thread) {
        (Some(home), _) => Some((home.clone(), None)),
        (None, Some((id, home))) => Some((home.clone(), Some(crate::threads::kv::get(&crate::threads::thread_key(home, id))["title"].as_str()?.to_owned()))),
        _ => None,
    })?;
    let projects = host::projects().await.unwrap_or_default();
    let project = projects.as_array().into_iter().flatten().find(|project| project["id"] == home.as_str()).and_then(|project| project["name"].as_str()).unwrap_or_else(|| basename(&home)).to_owned();
    with(|c| {
        let title = thread.clone().or_else(|| name(c));
        c.remote_name = Some(crate::remote::project_name(&project, title.as_deref()));
    });
    thread
}

/// The line that names a thread's session after the thread as it starts, as a rename of yours would, so its tab, its row in
/// Agents and the session's own name are the thread's title. Nothing for a session that has a name of its own.
fn name_thread(c: &mut Chat, title: Option<&str>) -> String {
    match title {
        Some(title) if !c.session.titled => {
            c.requests += 1;
            c.session.naming.name_as(c.requests, title)
        }
        _ => String::new(),
    }
}

/// The line that turns Remote Control on as the chat starts, with your setting on; nothing with it off.
fn remote_on_start(c: &mut Chat) -> String {
    if prefs::remote_on_start().get() { crate::remote::connect(&mut c.session.remote, c.remote_name.as_deref()) } else { String::new() }
}

/// The line that turns Remote Control on, under `name` when given, or off when it is on.
fn remote_line(c: &mut Chat, name: Option<&str>) -> String {
    match &c.session.remote {
        crate::remote::Remote::On(_) => crate::remote::disconnect(&mut c.session.remote),
        _ => crate::remote::connect(&mut c.session.remote, name),
    }
}

/// The composer's Remote Control button: on when it is off, and off when it is on.
pub fn toggle_remote() {
    write(|c, _| match c.session.remote {
        crate::remote::Remote::Connecting | crate::remote::Remote::Disconnecting(_) => None,
        _ => {
            let name = c.remote_name.clone();
            Some(remote_line(c, name.as_deref()))
        }
    });
}

/// The value the account picker gives the default account: not a name an account can have.
pub const DEFAULT_ACCOUNT: &str = "~";

/// Starts a chat under the account you picked in the message box (`DEFAULT_ACCOUNT` for the default one): here, in place
/// of a chat you haven't written in yet, else in a new tab beside this one, so a conversation never moves account.
pub fn pick_account(value: &str) {
    let name = match value {
        "" => return,
        DEFAULT_ACCOUNT => None,
        name => Some(name.to_owned()),
    };
    let written = with(|c| {
        let written = c.session.rows_in(..).any(|(_, row)| matches!(row, Row::Message { .. }));
        written.then(|| beside(c, json!({ "account": { "name": name } })))
    });
    if let Some(args) = written {
        return open_beside(&args);
    }
    with(|c| c.picked = Some(name));
    start_chat(None);
}

/// Goes on with a past session here, or, while this chat is in use, in a new tab beside it.
pub fn resume(id: &str) {
    let beside = with(|c| {
        if in_use(c) {
            return Some(beside(c, json!({ "resume": id })));
        }
        c.dirs.clear();
        c.forked_from = None;
        None
    });
    match beside {
        Some(args) => open_beside(&args),
        None => launch(Some(id.to_owned())),
    }
}

/// Starts a fork of the session `id` in a new tab beside this chat, which goes on running: the session as it is, or cut
/// before your message `before`. It keeps the folders you added here.
pub fn fork_beside(c: &Chat, id: &str, before: Option<&str>) -> Value {
    beside(c, json!({ "resume": id, "fork": true, "before": before, "dirs": c.dirs, "forkedFrom": name(c) }))
}

/// Opens Wings' Past sessions over the project, whose Resume goes on with a session in this chat (`resume`). One that ran
/// in another folder of the project goes on in a new chat beside this one, in that folder.
pub fn open_past() {
    task::spawn(async {
        let Ok(picked) = host::open_history_here().await else { return };
        let (Some(id), Some(cwd)) = (picked["resume"].as_str(), picked["cwd"].as_str()) else { return };
        match with(|c| (c.cwd != cwd).then(|| beside(c, json!({ "resume": id, "cwd": cwd })))) {
            Some(args) => open_beside(&args),
            None => resume(id),
        }
    });
}

/// Asks the Changes plugin to show its sidebar: a plugin can only open its own pages, so it hears this event instead.
pub fn open_changes() {
    drop(host::emit("open-changes", &Value::Null));
}

/// What the Changes button counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Summary {
    pub files: usize,
    pub added: usize,
    pub removed: usize,
    /// Files Claude changed outside the chat's folder, counted apart (only where the folder isn't in a git repo).
    pub elsewhere: usize,
}

/// What the repo has uncommitted: every file git shows changed against the last commit, or new and not ignored, with git's
/// counts, whoever changed it. Where the chat's folder isn't in a git repo (or until git has answered), what Claude changed in
/// this session under the folder, and how many others outside it. None when there is nothing.
pub fn changes(c: &Chat) -> Option<Summary> {
    if let Some(git) = &c.uncommitted {
        let (added, removed) = git.totals();
        return (!git.files.is_empty()).then_some(Summary { files: git.files.len(), added, removed, elsewhere: 0 });
    }
    let total = c.session.edits.total();
    let (here, elsewhere): (Vec<_>, Vec<_>) = total.files.into_iter().partition(|file| in_folder(c, &file.path));
    let (added, removed) = here.iter().fold((0, 0), |(added, removed), file| (added + file.added, removed + file.removed));
    (!here.is_empty()).then_some(Summary { files: here.len(), added, removed, elsewhere: elsewhere.len() })
}

/// Whether the full `path` is in the chat's folder and git shows it: tracked, or new and not ignored. Outside a repo, or
/// before git has answered, every file under the folder counts.
fn in_folder(c: &Chat, path: &str) -> bool {
    let Some(inside) = wings_plugin::paths::rest_as_git(&c.cwd, path).filter(|inside| !inside.is_empty()) else { return false };
    c.files.is_empty() || c.files.contains(&inside) || c.files.len() >= crate::mentions::MOST_FILES
}

/// The Changes button: the repo's uncommitted changes in the diff viewer, which takes comments. The viewer opens at once and
/// fills when git has answered. Where the folder isn't in a git repo, what Claude changed in this session.
pub fn review_changes() {
    check_edited_files();
    let (known, cwd, folder) = with(|c| (c.uncommitted.is_some(), c.cwd.clone(), c.folder.clone()));
    task::spawn(async move {
        let (title, root) = if known { ("Uncommitted changes", with(|c| c.uncommitted.as_ref().map(|git| git.root.clone())).unwrap_or_else(|| cwd.clone())) } else { ("Changes in this session", cwd.clone()) };
        let id = match diff::open(json!({ "title": title, "subtitle": folder, "cwd": root, "allowNewComments": true })).await {
            Ok(id) => id,
            Err(why) => return with(|c| c.session.say(Item::Error(format!("Couldn't open the changes: {why}")))),
        };
        with(|c| c.reviewing.push(id.as_str().unwrap_or_default().to_owned()));
        // Asked again, so the viewer shows the tree as it is now and not as it was at the last count.
        let shown = match crate::uncommitted::read(&cwd).await {
            Some(fresh) => {
                with(|c| c.uncommitted = Some(fresh.clone()));
                fresh.patch().await
            }
            None => Ok(with(|c| c.session.edits.all_patch(&c.cwd))),
        };
        let update = match shown {
            Ok(patch) if patch.is_empty() => json!({ "error": "Nothing is uncommitted." }),
            Ok(patch) => json!({ "patch": patch }),
            Err(why) => json!({ "error": why }),
        };
        drop(diff::update(&id, &update).await);
    });
}

/// The Review button of a turn's card: the diff viewer on what that turn's Edit, Write and NotebookEdit calls changed (between
/// positions `from` and `end`), from the calls' own results, so new files and files outside the folder show too. The viewer
/// opens at once, as `review_changes` does.
pub fn review_turn(from: usize, end: usize) {
    let (cwd, folder, patch) = with(|c| (c.cwd.clone(), c.folder.clone(), c.session.edits.patch(from, end, &c.cwd)));
    task::spawn(async move {
        let id = match diff::open(json!({ "title": "Changes in this turn", "subtitle": folder, "cwd": cwd, "allowNewComments": true })).await {
            Ok(id) => id,
            Err(why) => return with(|c| c.session.say(Item::Error(format!("Couldn't open the changes: {why}")))),
        };
        with(|c| c.reviewing.push(id.as_str().unwrap_or_default().to_owned()));
        let update = if patch.is_empty() { json!({ "error": "This turn left nothing to show." }) } else { json!({ "patch": patch }) };
        drop(diff::update(&id, &update).await);
    });
}

/// The branch's changes against `base`, the commit it left its target branch at, in the diff viewer under `title`, as
/// `review_changes` opens the uncommitted ones: the viewer opens at once and fills when git has answered.
pub fn review_against(title: String, root: String, base: String) {
    let (cwd, folder) = with(|c| (c.cwd.clone(), c.folder.clone()));
    task::spawn(async move {
        let id = match diff::open(json!({ "title": title, "subtitle": folder, "cwd": root, "allowNewComments": true })).await {
            Ok(id) => id,
            Err(why) => return with(|c| c.session.say(Item::Error(format!("Couldn't open the changes: {why}")))),
        };
        with(|c| c.reviewing.push(id.as_str().unwrap_or_default().to_owned()));
        let update = match crate::uncommitted::read_against(&cwd, Some(&base)).await {
            Some(fresh) => match fresh.patch().await {
                Ok(patch) if patch.is_empty() => json!({ "error": "Nothing differs from it." }),
                Ok(patch) => json!({ "patch": patch }),
                Err(why) => json!({ "error": why }),
            },
            None => json!({ "error": "git couldn't read the changes." }),
        };
        drop(diff::update(&id, &update).await);
    });
}

/// A comment typed in a viewer this chat opened (`{ diffId, path, side, line, endLine, quote, body, id }`, or `{ diffId,
/// delete: true, id }`), which the main passes on: kept like one from the Changes plugin's viewer.
pub(crate) fn viewer_comment(comment: &Value) {
    let Some(diff) = comment["diffId"].as_str().filter(|diff| with(|c| c.reviewing.iter().any(|open| open == diff))) else {
        return;
    };
    let mut data = comment.clone();
    data["id"] = format!("{diff}:{}", comment["id"]).into();
    data["chat"] = crate::review::key().into();
    review_comment(&data);
}

/// The suggested next message to show in the empty message box, if there is one.
pub fn suggested(c: &Chat) -> Option<&str> {
    let empty = c.draft.is_empty() && c.images.is_empty();
    c.session.suggestion.as_deref().filter(|_| empty && c.state == State::Running)
}

/// Puts the suggested next message in the message box, to send or change. The suggestion stays until a message is sent
/// or the next turn starts, so emptying the box shows it again.
pub fn accept_suggestion() {
    with(|c| {
        if let Some(text) = suggested(c).map(str::to_owned) {
            c.draft = text;
        }
    });
}

/// What of the draft the page draws, when no list is built from it: whether the box is empty (the suggestion shows in it)
/// and whether the send button has anything to send. None while a `/`, `@` or `#` word makes a list of what it matches.
fn drawn_from(c: &Chat) -> Option<(bool, bool)> {
    let list = c.draft.starts_with('/') || commands::mid_active(&c.draft).is_some() || mentions::active(&c.draft).is_some() || issues::active(&c.draft).is_some();
    (!list).then(|| (c.draft.is_empty(), c.draft.trim().is_empty()))
}

/// What you typed in the message box. Typing hides the suggestion and emptying the box shows it again; sending a message
/// dismisses it. False when the page draws the same as before the key, which is every key that neither empties nor fills
/// the box nor is in a `/`, `@` or `#` word: the field shows what was typed itself.
pub fn typed(value: &str) -> bool {
    let before = with(|c| drawn_from(c).zip(Some(c.session.suggestion.clone())));
    let held = with(|c| {
        c.draft = value.to_owned();
        c.slash_all = false;
        std::mem::take(&mut c.send_due)
    });
    // A `#word` lists issues, which are read the first time and then once a minute at most.
    if with(|c| !c.draft.starts_with('/') && issues::active(&c.draft).is_some()) {
        issues::want();
    }
    // Opening the slash menu has Claude Code look for skills on disk again: the menu shows its list at once and changes
    // in place when the new one comes (`commands_changed`).
    if with(|c| c.menu_reload.typed(&c.draft, host::now() as u64)) {
        write(|_, _| Some(session::ask(RELOAD_SKILLS, session::Request::ReloadSkills)));
    }
    let after = with(|c| drawn_from(c).zip(Some(c.session.suggestion.clone())));
    held || before.is_none() || before != after
}

/// Opens the usage or context dialog and reads what it shows: one request, from your click.
pub fn open_panel(panel: Panel) {
    write(|c, _| Some(show_panel(c, panel)));
}

fn show_panel(c: &mut Chat, panel: Panel) -> String {
    c.panel = Some(panel);
    if panel == Panel::Usage {
        // The accounts say whether a usage promotion runs, and it may have started since the chat did.
        crate::ring::reload_accounts(c.run);
    }
    c.session.open_view(panel)
}

/// Closes the usage or context dialog.
pub fn close_panel() {
    with(|c| c.panel = None);
}

/// Switches the usage dialog between the last day's contributors and the last week's.
pub fn set_panel_week(week: bool) {
    with(|c| c.panel_week = week);
}

pub fn toggle_output(id: &str) {
    with(|c| {
        if !c.open_outputs.remove(id) {
            c.open_outputs.insert(id.to_owned());
        }
    });
    crate::live_output::follow();
}

/// The page's outer split says whether the page is narrower than `view::head_full`, so the header and the composer's buttons
/// keep to icons, and whether the place card fits beside the pane (`card_fits`).
pub fn set_narrow(narrow: bool, card_fits: bool) {
    with(|c| {
        c.narrow = Some(narrow);
        c.card_fits = card_fits;
    });
}

/// A split under the page's outer one says whether the page is narrower than the header's `tier` (`view::head_at`).
pub fn set_head_narrow(tier: usize, narrow: bool) {
    with(|c| c.head_narrow[tier] = Some(narrow));
}

/// Opens what the background task `id` printed in a dialog, and reads it again: one request, from your click.
pub fn open_task(id: &str) {
    with(|c| c.task = Some(id.to_owned()));
    write(|c, _| c.session.read_task(id));
}

/// Reads the open task's output again.
pub fn refresh_task() {
    if let Some(id) = with(|c| c.task.clone()) {
        write(|c, _| c.session.read_task(&id));
    }
}

pub fn close_task() {
    with(|c| c.task = None);
}

/// Sends `text` as your message, or queues it while Claude works, as a click on a button does what typing it would.
pub fn send_text(text: &str) {
    write(|c, n| say(c, Outgoing::text(text), n));
}

/// Asks Claude to stop the scheduled task `id` (`scheduled.rs`).
pub fn stop_scheduled(id: &str) {
    let ask = with(|c| c.session.scheduled.stop(id));
    if let Some(ask) = ask {
        send_text(&ask);
    }
}

/// Stops the background task `id`.
pub fn stop_task(id: &str) {
    write(|c, _| c.session.stop_task(id));
}

/// Opens the rewind dialog for your message `uuid`, with the dry run that lists the files restoring its code changes.
pub fn open_rewind(uuid: &str) {
    write(|c, _| c.session.open_rewind(uuid));
}

/// Restores what the rewind dialog's choice says.
pub fn restore(how: Restore) {
    write(|c, _| c.session.restore(how));
}

pub fn close_rewind() {
    with(|c| c.session.rewind = None);
}

/// A panel section's fold was clicked: kept for every chat and every restart.
pub fn set_panel_open(key: &str, open: bool) {
    // This frame changes at once, at once; the other frames (the sidebar's) hear the setting.
    let closed = with(|c| {
        c.panel_closed.retain(|shut| shut != key);
        if !open {
            c.panel_closed.push(key.to_owned());
        }
        c.panel_closed.clone()
    });
    drop(prefs::panel_closed().set(closed));
}

/// Opens or shuts a finished turn's work, by its key (`view::work_key`), or the earlier notes of its trail.
pub fn toggle_work(key: &str) {
    with(|c| {
        if !c.open_steps.remove(key) {
            c.open_steps.insert(key.to_owned());
        }
    });
    crate::live_output::follow();
}

pub fn toggle_steps(first: usize) {
    with(|c| {
        let key = c.step_key(first);
        if !c.open_steps.remove(&key) {
            c.open_steps.insert(key);
        }
    });
    crate::live_output::follow();
}

impl Chat {
    /// The key of the node the row at `at` is drawn as: the conversation's entry it is, so it stays the same node as rows
    /// come and go before it, or its place for a row with none (a card, a subagent's row).
    pub fn row_key(&self, at: usize) -> String {
        self.session.entry_id(at).map_or_else(|| at.to_string(), str::to_owned)
    }

    /// What a group of steps is kept open by: the conversation's entry its first row is, so it stays open as rows come and
    /// go before it, or its place for a row with none (a subagent's).
    pub fn step_key(&self, first: usize) -> String {
        self.session.entry_id(first).map_or_else(|| format!("at-{first}"), str::to_owned)
    }

    /// Forgets the open groups the conversation no longer has, after a rewind.
    pub fn keep_steps(&mut self) {
        let (session, shown) = (&self.session, self.session.walk().end);
        self.open_steps.retain(|key| match key.strip_prefix("at-").and_then(|at| at.parse::<usize>().ok()) {
            Some(at) => at < shown,
            None => session.place_of_entry(key).is_some(),
        });
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod provider_tests;

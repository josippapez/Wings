//! Past sessions: the sheet that opens from the View menu or the palette (the desktop's `history-sheet.tsx`), and the
//! search it shares with the palette. It lists the Claude Code and OpenCode sessions in this project or in every
//! project, narrowed by words, last activity and branch. Resuming one opens it where it started, in a new tab, as the
//! desktop's `launchSession` does: in the project that holds its folder, or in a project made of that folder.

use crate::workspace::NotifyWorkspace;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{
    AnyElement, ClipboardItem, Context, Div, Entity, FocusHandle, FontWeight,
    HighlightStyle, KeyDownEvent, MouseButton, Role, SharedString, Stateful, StyledText,
    Pixels, Subscription, Task, Window, div, prelude::*, px, relative, rgb, };
use crate::theme::rgba;
use wings_agents::{
    ai::{Ai, Made},
    history::{Agent, Filter, History, Hit, Results, Role as Speaker, Snippet, highlights, terms},
};
use wings_plugins::{
    panes::{power_shell_line, power_shell_name, power_shell_quote},
    manifest::View,
    transcript::{account_of, bring_transcript},
};
use wings_spaces::claude_accounts;

use crate::{
    agents::AgentState,
    host::SessionSource,
    icons::{Icon, icon},
    projects::shell_quote,
    text_field::{FieldEvent, TextField},
    theme,
    ui::{
        self, ButtonSize, Variant,
        behaviors::{Align, EscapeExt, TrapTabExt, note_press, popup_on_parent, was_open},
        motion,
    },
};

use super::Workspace;
use crate::page::plugin::SessionParent;

/// Sessions listed at first, and added by each "Show more".
const PAGE: usize = 100;
/// Typing waits this long before searching, so a word typed at speed searches once.
const TYPING: Duration = Duration::from_millis(150);
/// OpenCode's sessions load in the background, so the sheet asks again this often while they do.
const OPENCODE_POLL: Duration = Duration::from_secs(1);
/// How long "Copied" stays on the menu item.
const COPIED: Duration = Duration::from_millis(1500);
const DAY: u64 = 86_400_000;
/// Programs that sit at a prompt, which a typed command reaches (the desktop's `isShellCommand`).
#[cfg(not(windows))]
pub(super) const SHELLS: [&str; 11] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "elvish", "xonsh",
];
/// The detector gives Windows' names in lower case without `.exe`.
#[cfg(windows)]
pub(super) const SHELLS: [&str; 14] = [
    "sh", "bash", "zsh", "fish", "dash", "ksh", "tcsh", "csh", "nu", "elvish", "xonsh", "pwsh", "powershell", "cmd",
];

/// A session to continue, and where it started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SessionRef {
    pub id: String,
    pub cwd: String,
    pub agent: Agent,
    /// A Claude session's transcript, in the folder of the account it ran under.
    pub transcript: Option<PathBuf>,
}

impl SessionRef {
    /// The session behind a hit, where it started; none when the hit doesn't say.
    pub(super) fn of_hit(hit: &Hit) -> Option<Self> {
        Some(Self {
            id: hit.id.clone(),
            cwd: hit.cwd.clone()?,
            agent: hit.agent,
            transcript: hit.transcript.clone(),
        })
    }
}

/// A session's name for a list: its title, else the name Wings made, else its first prompt.
pub(super) fn hit_title(hit: &Hit) -> String {
    one_line(
        hit.title
            .as_deref()
            .or(hit.name.as_deref())
            .or(hit.first_prompt.as_deref())
            .unwrap_or("Untitled session"),
    )
}

/// Sessions that belong under another, by id: the one each belongs under, and the name to list it by when it has one.
pub(super) type Parents = HashMap<String, (String, Option<String>)>;

/// The history behind the sheet and the palette, kept between searches so each one reads only what was added.
#[derive(Clone)]
pub(super) struct Sessions {
    history: Arc<History>,
    source: Option<SessionSource>,
    /// Names untitled sessions, when Settings chose a model.
    ai: Option<Arc<Ai>>,
    /// What each plugin said belongs under another (`setSessionParents`), by plugin.
    parents: Arc<Mutex<HashMap<String, Vec<SessionParent>>>>,
}

impl Sessions {
    pub fn new(source: Option<SessionSource>, ai: Option<Arc<Ai>>) -> Self {
        Self {
            history: Arc::default(),
            source,
            ai,
            parents: Arc::default(),
        }
    }

    /// What `plugin` says belongs under another, in place of what it said before.
    pub fn set_parents(&self, plugin: &str, parents: Vec<SessionParent>) {
        self.parents.lock().unwrap().insert(plugin.to_owned(), parents);
    }

    /// What every plugin says belongs under another.
    pub(super) fn parents(&self) -> Parents {
        let plugins = self.parents.lock().unwrap();
        plugins
            .values()
            .flatten()
            .map(|p| (p.session.clone(), (p.parent.clone(), p.title.clone())))
            .collect()
    }

    /// Makes the next name or summary `ai` has queued, from these sessions. Blocks while the queue is empty and while the
    /// model runs: call it in a loop on a thread of its own.
    pub fn ai_work(&self, ai: &Ai) -> Result<Option<Made>, String> {
        let folders = match &self.source {
            None => Vec::new(),
            Some(SessionSource::Folders(folders)) => folders.clone(),
            Some(SessionSource::Accounts(default)) => {
                claude_accounts::dirs_with_default(default.clone())
            }
        };
        ai.work(&self.history, &folders)
    }

    /// Fuses what the semantic index finds into each search (`History::set_semantic`).
    pub fn set_semantic(&self, semantic: Arc<wings_agents::semantic::Semantic>) {
        self.history.set_semantic(semantic);
    }

    /// Reads transcripts, which takes a while the first time: call it off the main thread.
    pub fn search(&self, query: &str, filter: &Filter, limit: usize) -> Results {
        let folders = match &self.source {
            None => {
                return Results {
                    sessions: Vec::new(),
                    total: 0,
                    branches: Vec::new(),
                    opencode_loading: false,
                    semantic_loading: false,
                };
            }
            Some(SessionSource::Folders(folders)) => folders.clone(),
            Some(SessionSource::Accounts(default)) => {
                // OpenCode's sessions load in the background, so this search answers with what is there.
                if self.history.begin_opencode() {
                    let history = self.history.clone();
                    std::thread::spawn(move || history.run_opencode());
                }
                claude_accounts::dirs_with_default(default.clone())
            }
        };
        let mut results = self.history.search(&folders, query, filter, limit);
        if let Some(ai) = &self.ai {
            ai.name_hits(&mut results.sessions);
        }
        results
    }

    /// Runs Claude Code's `search_history` or `read_session`, or `None` for another tool. OpenCode's sessions are loaded
    /// first, since the caller can't ask again later. Reads transcripts: call it off the main thread.
    pub fn call_tool(
        &self,
        name: &str,
        arguments: &serde_json::Value,
    ) -> Option<Result<String, String>> {
        let folders = match &self.source {
            None => Vec::new(),
            Some(SessionSource::Folders(folders)) => folders.clone(),
            Some(SessionSource::Accounts(default)) => {
                if matches!(name, "search_history" | "read_session") {
                    self.history.sync_opencode();
                }
                claude_accounts::dirs_with_default(default.clone())
            }
        };
        wings_agents::history::call_tool(&self.history, &folders, name, arguments)
    }

    /// The default account's folder, where a terminal with no account of its own runs Claude Code.
    pub fn default_account(&self) -> Option<PathBuf> {
        match &self.source {
            Some(SessionSource::Accounts(default)) => Some(default.clone()),
            Some(SessionSource::Folders(folders)) => folders.first().cloned(),
            None => None,
        }
    }

    /// The account a hit ran under, by name, when it isn't the default one.
    pub(super) fn account_label(&self, hit: &Hit) -> Option<SharedString> {
        let account = account_of(hit.transcript.as_deref()?)?;
        claude_accounts::label(account, &self.default_account()?).map(SharedString::new)
    }
}

/// The sessions with each one that belongs under another right after it, named as `parents` says, and which ones are
/// under another. One stays in its own place when the one it belongs under isn't listed, or is under a third itself.
pub(super) fn nest(hits: Vec<Hit>, parents: &Parents) -> (Vec<Hit>, Vec<bool>) {
    let listed: HashSet<String> = hits.iter().map(|hit| hit.id.clone()).collect();
    let under = |id: &str| parents.get(id).map(|(parent, _)| parent).filter(|parent| listed.contains(*parent));
    let nested: HashSet<String> = hits
        .iter()
        .filter(|hit| under(&hit.id).is_some_and(|parent| under(parent).is_none()))
        .map(|hit| hit.id.clone())
        .collect();
    let mut children: HashMap<String, Vec<Hit>> = HashMap::new();
    let mut top = Vec::new();
    for mut hit in hits {
        if let Some((parent, title)) = parents.get(&hit.id) {
            if let Some(title) = title {
                hit.title = Some(title.clone());
            }
            if nested.contains(&hit.id) {
                children.entry(parent.clone()).or_default().push(hit);
                continue;
            }
        }
        top.push(hit);
    }
    let mut list = (Vec::new(), Vec::new());
    for hit in top {
        let under = children.remove(&hit.id).unwrap_or_default();
        list.0.push(hit);
        list.1.push(false);
        for child in under {
            list.0.push(child);
            list.1.push(true);
        }
    }
    list
}

/// How a manifest's `resumes` names the agent.
fn agent_key(agent: Agent) -> &'static str {
    match agent {
        Agent::Claude => "claude",
        Agent::OpenCode => "opencode",
    }
}

/// The views that declare they can resume sessions of `agent`.
fn resuming(views: &[View], agent: Agent) -> impl Iterator<Item = &View> {
    views.iter().filter(move |view| view.resumes.iter().any(|name| name == agent_key(agent)))
}

/// The words that continue a session. `None` when `id` isn't one of the agent's: it gets typed into a shell, so nothing
/// else goes through.
fn resume_words(agent: Agent, id: &str) -> Option<[&str; 3]> {
    match agent {
        Agent::Claude if claude_id(id) => Some(["claude", "--resume", id]),
        Agent::OpenCode if opencode_id(id) => Some(["opencode", "--session", id]),
        _ => None,
    }
}

/// `words`, the program first, as the line a pane's shell reads. A pane on Windows runs PowerShell.
fn shell_line(words: &[&str], windows: bool) -> String {
    if windows {
        let set = |name: &str| std::env::var_os(name).is_some();
        let name = power_shell_name(words[0]);
        let words: Vec<&str> = std::iter::once(name.as_str()).chain(words[1..].iter().copied()).collect();
        power_shell_line(&words, &[], set)
    } else {
        words.iter().map(|word| shell_quote(word)).collect::<Vec<_>>().join(" ")
    }
}

/// Whether a line typed for a pane's shell reaches one in a pane running `program`, else why not. On Windows only
/// PowerShell reads those lines (`in_folder`): in cmd, a `&` in a folder's name would run what follows it.
fn reads_typed_lines(program: &str, windows: bool) -> Result<(), &'static str> {
    if windows && matches!(program, "pwsh" | "powershell") || !windows && SHELLS.contains(&program) {
        Ok(())
    } else if windows && SHELLS.contains(&program) {
        Err("The focused pane isn't running PowerShell")
    } else {
        Err("The focused pane is running a program")
    }
}

/// The line that goes to the folder `dir` and runs `command` there, with the command's Enter at its end if it has one.
/// Windows PowerShell has no `&&`, and `-LiteralPath` reads `[` in a folder's name as itself.
pub(super) fn in_folder(dir: &str, command: &str, windows: bool) -> String {
    if !windows {
        return format!("cd {} && {command}", shell_quote(dir));
    }
    let (command, enter) = match command.strip_suffix('\r') {
        Some(command) => (command, "\r"),
        None => (command, ""),
    };
    let dir = power_shell_quote(dir);
    format!("Set-Location -LiteralPath {dir}; if ($?) {{ {command} }}{enter}")
}

/// The line to copy that resumes a session from any folder, under the `account` it is in if that isn't your usual one.
/// PowerShell has no variable for one command only, so there it stays set in that terminal.
fn copied_line(cwd: &str, account: Option<&str>, command: &str, windows: bool) -> String {
    let command = match account {
        Some(account) if windows => {
            format!("$env:CLAUDE_CONFIG_DIR={}; {command}", power_shell_quote(account))
        }
        Some(account) => format!("CLAUDE_CONFIG_DIR={} {command}", shell_quote(account)),
        None => command.to_owned(),
    };
    in_folder(cwd, &command, windows)
}

/// The line that continues a session, without its Enter.
pub(super) fn resume_command(agent: Agent, id: &str) -> Option<String> {
    resume_words(agent, id).map(|words| shell_line(&words, cfg!(windows)))
}

/// The line a restored pane types to continue its saved session, Enter included, as the desktop's `resumeLine`: Claude
/// Code's with the flags it was started with, unless one holds a control character, which would act as a key press.
pub(super) fn resume_line(session: &crate::saved::SavedSession) -> Option<String> {
    resume_line_in(session, cfg!(windows))
}

fn resume_line_in(session: &crate::saved::SavedSession, windows: bool) -> Option<String> {
    use crate::saved::SessionKind;
    let agent = match session.kind {
        SessionKind::Claude => Agent::Claude,
        SessionKind::Opencode => Agent::OpenCode,
    };
    let mut words = resume_words(agent, &session.id)?.to_vec();
    if agent == Agent::Claude {
        words[0] = claude_program(session);
        words.extend(flags(&session.args));
    }
    Some(shell_line(&words, windows) + "\r")
}

/// The command a Claude Code session was started with: its wrapper, like `claude-rtk`, or `claude`.
fn claude_program(session: &crate::saved::SavedSession) -> &str {
    session.launcher.as_deref().filter(|name| typeable(name)).unwrap_or("claude")
}

/// What a restored pane types to bring its agent back: `resume_line`, except for a Claude Code session with no
/// transcript in the account at `claude_dir`, which `--resume` can't find. Claude Code writes the transcript with the
/// first message, so that is an agent you started and never wrote to, and a new one starts with the same flags.
pub(super) fn restore_line(
    session: &crate::saved::SavedSession,
    claude_dir: Option<&Path>,
) -> Option<String> {
    let resume = resume_line(session)?;
    match claude_dir {
        Some(dir)
            if session.kind == crate::saved::SessionKind::Claude
                && !has_transcript(dir, &session.id) =>
        {
            let mut words = vec![claude_program(session)];
            words.extend(flags(&session.args));
            Some(shell_line(&words, cfg!(windows)) + "\r")
        }
        _ => Some(resume),
    }
}

/// Whether the account at `claude_dir` has the Claude Code session `id`: `projects/<folder>/<id>.jsonl`.
fn has_transcript(claude_dir: &Path, id: &str) -> bool {
    let file = format!("{id}.jsonl");
    std::fs::read_dir(claude_dir.join("projects"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|folder| folder.path().join(&file).is_file())
}

/// The flags a Claude Code session started with, unless one holds a control character, which would act as a key press.
fn flags(args: &[String]) -> impl Iterator<Item = &str> {
    let typed = args.iter().all(|arg| typeable(arg));
    args.iter().filter(move |_| typed).map(String::as_str)
}

/// The line that starts a copy of a session. Only Claude Code can fork.
pub(super) fn fork_command(agent: Agent, id: &str) -> Option<String> {
    (agent == Agent::Claude && claude_id(id)).then(|| {
        shell_line(&["claude", "--resume", id, "--fork-session"], cfg!(windows))
    })
}

/// A session id as Claude Code makes them: a UUID.
fn claude_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

/// A session id as OpenCode makes them: `ses_` and letters and digits.
fn opencode_id(id: &str) -> bool {
    id.strip_prefix("ses_")
        .is_some_and(|rest| rest.len() >= 8 && rest.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// What is typed into a terminal reaches a shell, where a control character acts as a key press.
fn typeable(text: &str) -> bool {
    !text.chars().any(|c| c.is_control())
}

/// Text on one line, as a web page shows it: runs of white space are a single space.
pub(super) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "5 minutes ago", "yesterday": how `Intl.RelativeTimeFormat` says it in English with `numeric: "auto"`, but "just now"
/// for under a minute, as plugins and the Project page say it.
pub(super) fn ago(now: u64, then: u64) -> String {
    let round = |x: f64| (x + 0.5).floor() as i64;
    let minutes = round((then as f64 - now as f64) / 60_000.0);
    if minutes.abs() < 60 {
        return relative_time(minutes, "minute");
    }
    let hours = round(minutes as f64 / 60.0);
    if hours.abs() < 24 {
        return relative_time(hours, "hour");
    }
    relative_time(round(hours as f64 / 24.0), "day")
}

fn relative_time(count: i64, unit: &str) -> String {
    match (count, unit) {
        (0, "minute") => "just now".into(),
        (0, "hour") => "this hour".into(),
        (0, _) => "today".into(),
        (-1, "day") => "yesterday".into(),
        (1, "day") => "tomorrow".into(),
        (count, _) => {
            let (n, s) = (count.abs(), if count.abs() == 1 { "" } else { "s" });
            if count < 0 {
                format!("{n} {unit}{s} ago")
            } else {
                format!("in {n} {unit}{s}")
            }
        }
    }
}

/// The line under a session's title: when it was last active, on which branch, in which folder unless it is the
/// project's own (by its path from the project, or by its last part over every project or outside this one), and how
/// many messages matched when more than one did. `project` is this project's folder.
fn session_meta(hit: &Hit, now: u64, project: &str, all: bool) -> String {
    let place = hit.cwd.as_deref().and_then(|cwd| {
        if cwd == project {
            return None;
        }
        match cwd.strip_prefix(&format!("{project}/")) {
            Some(inside) if !all => Some(inside.to_owned()),
            _ => cwd
                .rsplit('/')
                .find(|part| !part.is_empty())
                .map(str::to_owned),
        }
    });
    format!(
        "{}{}{}{}",
        ago(now, hit.last_active_ms),
        hit.git_branch
            .as_ref()
            .map_or(String::new(), |b| format!(" on {b}")),
        place.map_or(String::new(), |p| format!(" in {p}")),
        if hit.matches > 1 {
            format!(" · {} matching messages", hit.matches)
        } else {
            String::new()
        },
    )
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Last activity, as the sheet's second row of buttons offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Since {
    Any,
    Today,
    Week,
    Month,
}

impl Since {
    const ALL: [Since; 4] = [Since::Any, Since::Today, Since::Week, Since::Month];

    fn label(self) -> &'static str {
        match self {
            Since::Any => "Any time",
            Since::Today => "Today",
            Since::Week => "7 days",
            Since::Month => "30 days",
        }
    }

    /// The earliest last activity that counts, in ms since 1970.
    fn ms(self) -> Option<u64> {
        match self {
            Since::Any => None,
            Since::Today => {
                let start = chrono::Local::now()
                    .date_naive()
                    .and_hms_opt(0, 0, 0)?
                    .and_local_timezone(chrono::Local)
                    .earliest()?;
                u64::try_from(start.timestamp_millis()).ok()
            }
            Since::Week => Some(now_ms().saturating_sub(7 * DAY)),
            Since::Month => Some(now_ms().saturating_sub(30 * DAY)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Menu {
    Branch,
    /// A session's "more" menu, by its id.
    Session(String),
}

pub(super) struct Sheet {
    field: Entity<TextField>,
    focus: FocusHandle,
    /// Every project's sessions, not just this one's.
    pub(super) all: bool,
    since: Since,
    pub(super) branch: Option<String>,
    limit: usize,
    pub(super) results: Option<Results>,
    /// The account each of `results.sessions` ran under, by name, when it isn't the default one.
    pub(super) accounts: Vec<Option<SharedString>>,
    /// Which of `results.sessions` sit under the one before them, as a project's threads under its chat.
    pub(super) nested: Vec<bool>,
    searching: bool,
    menu: Option<Menu>,
    /// The session whose resume command was copied a moment ago.
    copied: Option<String>,
    /// The search under way; a newer one replaces it.
    load: Option<Task<()>>,
    reset_copied: Option<Task<()>>,
    /// The page that opened the sheet to continue a session in its own tab, like a Claude chat.
    resume_in: Option<ResumeIn>,
    _events: Subscription,
}

/// A page's `openHistory`: Resume continues a session of one of `agents` in the page, which `reply` tells.
pub(super) struct ResumeIn {
    agents: Vec<String>,
    reply: crate::page::runtime::Reply,
}

impl Workspace {
    /// Opens the sheet, or takes the keys back to its search field.
    pub(super) fn open_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(sheet) = &self.sheet {
            sheet
                .field
                .update(cx, |field, cx| field.select_all(window, cx));
            return;
        }
        // Settings is a dialog of its own, which the sheet would take the keys from.
        if self.settings.is_some() {
            return;
        }
        self.palette = None;
        let field = cx.new(|cx| {
            TextField::new(
                Role::SearchInput,
                "Search past sessions",
                "Search prompts, replies, titles, files",
                px(ui::SHEET_SEARCH_WIDTH),
                cx,
            )
        });
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| match event {
            FieldEvent::Changed => {
                if let Some(sheet) = &mut this.sheet {
                    sheet.limit = PAGE;
                }
                this.search_history(cx);
            }
            FieldEvent::Submit { .. } => {}
            FieldEvent::Cancel => this.escape_history(window, cx),
        });
        field.update(cx, |field, cx| field.select_all(window, cx));
        self.sheet = Some(Sheet {
            field,
            focus: cx.focus_handle(),
            all: false,
            since: Since::Any,
            branch: None,
            limit: PAGE,
            results: None,
            accounts: Vec::new(),
            nested: Vec::new(),
            searching: false,
            menu: None,
            copied: None,
            load: None,
            reset_copied: None,
            resume_in: None,
            _events: events,
        });
        self.search_history(cx);
        cx.notify_workspace();
    }

    /// Opens the sheet for a page that continues sessions of `agents` in its own tab: Resume of one of those, in this
    /// project, goes to the page (`resume_in_page`). A page that asked before and is still waiting gets null.
    pub(super) fn open_history_resuming(
        &mut self,
        agents: Vec<String>,
        reply: crate::page::runtime::Reply,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_history(window, cx);
        let Some(sheet) = &mut self.sheet else {
            return reply.ok("null".into());
        };
        if let Some(before) = sheet.resume_in.replace(ResumeIn { agents, reply }) {
            before.reply.ok("null".into());
        }
        cx.notify_workspace();
    }

    /// Whether Resume continues `session` in the page that opened the sheet: one of its agents', in the project on screen,
    /// where the page's tab is.
    pub(super) fn page_resumes(&self, session: &SessionRef) -> bool {
        let agent = agent_key(session.agent);
        let page = self.sheet.as_ref().and_then(|sheet| sheet.resume_in.as_ref());
        page.is_some_and(|page| page.agents.iter().any(|name| name == agent))
            && self.holder(Path::new(&session.cwd)).as_deref() == Some(self.config.project.as_path())
    }

    /// Hands `session` to the page that opened the sheet, which continues it in its tab, and closes the sheet.
    pub(super) fn resume_in_page(&mut self, session: &SessionRef, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.sheet.as_mut().and_then(|sheet| sheet.resume_in.take()) {
            page.reply.ok(serde_json::json!({ "resume": session.id, "cwd": session.cwd }).to_string());
        }
        self.close_history(window, cx);
    }

    /// Escape: closes an open menu first, then the sheet.
    fn escape_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.sheet.as_mut() {
            Some(Sheet {
                menu: menu @ Some(_),
                ..
            }) => {
                *menu = None;
                cx.notify_workspace();
            }
            _ => self.close_history(window, cx),
        }
    }

    /// Closes the sheet and gives the keys back to what had them: the pane you were in.
    pub(super) fn close_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mut sheet) = self.sheet.take() {
            if let Some(page) = sheet.resume_in.take() {
                page.reply.ok("null".into());
            }
            self.leave("sheet", sheet, motion::SHEET_IN, cx);
            self.show_again(window, cx);
        }
    }

    /// Searches again with what the sheet asks for, and shows the answer when it comes.
    fn search_history(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        let query = sheet.field.read(cx).text.clone();
        let parents = self.sessions.parents();
        let filter = Filter {
            project: (!sheet.all).then(|| self.config.project.to_string_lossy().into_owned()),
            branch: sheet.branch.clone(),
            since_ms: sheet.since.ms(),
            parents: parents.iter().map(|(id, (parent, _))| (id.clone(), parent.clone())).collect(),
        };
        let limit = sheet.limit;
        let sessions = self.sessions.clone();
        sheet.searching = true;
        sheet.load = Some(cx.spawn(async move |this, cx| {
            if !query.trim().is_empty() {
                cx.background_executor().timer(TYPING).await;
            }
            let (found, accounts, nested) = cx
                .background_executor()
                .spawn(async move {
                    let mut found = sessions.search(&query, &filter, limit);
                    let nested;
                    (found.sessions, nested) = nest(std::mem::take(&mut found.sessions), &parents);
                    let accounts = found
                        .sessions
                        .iter()
                        .map(|hit| sessions.account_label(hit))
                        .collect();
                    (found, accounts, nested)
                })
                .await;
            // Still loading OpenCode's sessions, or the semantic index's helper: the sheet asks again.
            let loading = found.opencode_loading || found.semantic_loading;
            this.update(cx, |this, cx| {
                if let Some(sheet) = &mut this.sheet {
                    sheet.results = Some(found);
                    sheet.accounts = accounts;
                    sheet.nested = nested;
                    sheet.searching = false;
                    cx.notify_workspace();
                }
            })
            .ok();
            if loading {
                cx.background_executor().timer(OPENCODE_POLL).await;
                this.update(cx, |this, cx| this.search_history(cx)).ok();
            }
        }));
        cx.notify_workspace();
    }

    /// Changes what the sheet asks for, and searches again from the first page.
    pub(super) fn refine_history(
        &mut self,
        change: impl FnOnce(&mut Sheet),
        cx: &mut Context<Self>,
    ) {
        if let Some(sheet) = &mut self.sheet {
            change(sheet);
            sheet.limit = PAGE;
            sheet.menu = None;
        }
        self.search_history(cx);
    }

    /// The session behind a hit, if there's a folder to continue it in: its own, else this project's when only this
    /// project's sessions are listed.
    pub(super) fn session_of(&self, hit: &Hit) -> Option<SessionRef> {
        let all = self.sheet.as_ref().is_some_and(|sheet| sheet.all);
        let cwd = hit
            .cwd
            .clone()
            .or_else(|| (!all).then(|| self.config.project.to_string_lossy().into_owned()))?;
        Some(SessionRef {
            id: hit.id.clone(),
            cwd,
            agent: hit.agent,
            transcript: hit.transcript.clone(),
        })
    }

    /// The project a session opens in, and the line that continues it there: the project that holds the session's
    /// folder, else a new project made of the folder. A fork starts a copy of the session.
    pub(super) fn launch_plan(
        &mut self,
        session: &SessionRef,
        fork: bool,
    ) -> Result<(PathBuf, String), String> {
        let command = if fork {
            fork_command(session.agent, &session.id)
        } else {
            resume_command(session.agent, &session.id)
        }
        .ok_or("It has no id the agent can continue.")?;
        if !typeable(&session.cwd) {
            return Err("Its folder has a name that can't be typed.".into());
        }
        let cwd = Path::new(&session.cwd);
        let project = self.project_holding(&session.cwd)?;
        let line = if cwd == project {
            command
        } else {
            in_folder(&session.cwd, &command, cfg!(windows))
        };
        Ok((project, line + "\r"))
    }

    /// The project that holds the folder `cwd`, else a new project made of it.
    fn project_holding(&mut self, cwd: &str) -> Result<PathBuf, String> {
        self.check_folder(cwd)?;
        let folder = Path::new(cwd);
        match self.holder(folder) {
            Some(path) => Ok(path),
            None if folder.is_dir() => {
                let added = self.spaces.add(cwd);
                self.projects = self.spaces.entries();
                Ok(added.path.into())
            }
            None => Err(format!("{cwd} isn't there any more.")),
        }
    }

    /// Refuses a session's folder that Windows mustn't be asked about, before a shell or Wings goes there: it comes from
    /// a file on disk, and on a network path that sends your login to that server.
    fn check_folder(&self, cwd: &str) -> Result<(), String> {
        let projects = self.projects.iter().filter_map(|project| project.path.to_str());
        if wings_spaces::paths::may_open(cwd, projects) {
            Ok(())
        } else {
            Err(format!("{cwd} isn't on a drive or inside a Wings project."))
        }
    }

    /// The innermost project that holds `folder`.
    pub(super) fn holder(&self, folder: &Path) -> Option<PathBuf> {
        let homes = self.homes.iter().map(|home| &home.path);
        self.projects
            .iter()
            .map(|project| &project.path)
            .chain(homes)
            .filter(|path| folder.starts_with(path))
            .max_by_key(|path| path.as_os_str().len())
            .cloned()
    }

    /// The views of running plugins that can continue a session of `agent`, as (plugin, view, title).
    pub(super) fn resume_views(&self, agent: Agent) -> Vec<(String, String, String)> {
        self.plugins
            .iter()
            .flat_map(|installed| {
                let views = &installed.plugin.manifest.contributes.views;
                resuming(views, agent)
                    .filter(move |view| installed.pages.iter().any(|page| page.id == view.id))
                    .map(move |view| (installed.id.clone(), view.id.clone(), view.title.clone()))
            })
            .collect()
    }

    /// Opens a session in a plugin's view that resumes sessions of its agent (see `resume_views`), in the project that
    /// holds its folder, with the `{ resume, cwd, program }` the Chat badge opens it with. The plugin runs the agent.
    pub(super) fn resume_in_view(
        &mut self,
        session: &SessionRef,
        plugin: &str,
        view: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_history(window, cx);
        if let Err(error) = self.launch_in_view(session, plugin, view, window, cx) {
            self.show_notice("Couldn't resume the session".into(), error, cx);
        }
    }

    fn launch_in_view(
        &mut self,
        session: &SessionRef,
        plugin: &str,
        view: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        // The same check as a terminal's: only an id the agent itself writes.
        resume_command(session.agent, &session.id).ok_or("It has no id the agent can continue.")?;
        let project = self.project_holding(&session.cwd)?;
        self.switch_project(project, window, cx);
        let args = serde_json::json!({ "resume": session.id, "cwd": session.cwd, "program": agent_key(session.agent) });
        if self.open_plugin_view(plugin, view, Some(args), window, cx) {
            Ok(())
        } else {
            Err(format!("{plugin} isn't running a page named {view}."))
        }
    }

    /// Opens a session in a new tab where it started (see `launch_plan`), under the account of the project there.
    pub(super) fn launch_session(
        &mut self,
        session: &SessionRef,
        fork: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let (project, input) = self.launch_plan(session, fork)?;
        self.bring_over(session, self.spaces.claude_config_dir(&project))?;
        self.switch_project(project, window, cx);
        self.new_terminal(window, cx);
        if let Some(pane) = self.focused_pane() {
            self.type_into(pane, &input, window, cx);
        }
        Ok(())
    }

    /// Resumes a session picked from a list (the palette, the sidebar's Recent) in a new tab where it started, and says
    /// so when it can't.
    pub(super) fn resume_past(&mut self, session: &SessionRef, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(error) = self.launch_session(session, false, window, cx) {
            self.show_notice("Couldn't resume the session".into(), error, cx);
        }
    }

    /// Copies a session's transcript into the account in folder `account`, `None` being the default one, when it ran
    /// under another (see `bring_transcript`).
    fn bring_over(&self, session: &SessionRef, account: Option<PathBuf>) -> Result<(), String> {
        let (Some(transcript), Some(target)) = (
            &session.transcript,
            account.or_else(|| self.sessions.default_account()),
        ) else {
            return Ok(());
        };
        bring_transcript(transcript, &target).map_err(|error| {
            format!(
                "Its transcript couldn't be copied to the account in {}: {error}",
                target.display()
            )
        })
    }

    /// Types `text` into a pane's shell, as the keys would.
    pub(super) fn type_into(
        &mut self,
        pane: usize,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use gpui::EntityInputHandler;
        if let Some(view) = self.terminal(pane) {
            view.update(cx, |view, cx| {
                view.replace_text_in_range(None, text, window, cx)
            });
        }
    }

    /// The focused pane, if it sits at a shell prompt, which a typed command reaches; else why not.
    fn prompt_pane(&self) -> Result<usize, &'static str> {
        let pane = self.focused_pane().ok_or("No tab is open")?;
        let program = self.pane_info.get(&pane).map_or("", |info| info.command.as_str());
        reads_typed_lines(program, cfg!(windows)).map(|()| pane)
    }

    /// Types the resume command into the focused pane, after a `cd` if it isn't in the session's folder.
    pub(super) fn resume_here(
        &mut self,
        session: &SessionRef,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Ok(pane), Some(command)) = (
            self.prompt_pane(),
            resume_command(session.agent, &session.id),
        ) else {
            return;
        };
        if !typeable(&session.cwd) {
            return;
        }
        if let Err(error) = self.check_folder(&session.cwd) {
            self.show_notice("Couldn't resume the session".into(), error, cx);
            return;
        }
        let here = self
            .pane_info
            .get(&pane)
            .and_then(|info| info.cwd.as_deref());
        let line = if here == Some(session.cwd.as_str()) {
            command
        } else {
            in_folder(&session.cwd, &command, cfg!(windows))
        };
        let account = self
            .panes
            .get(&pane)
            .and_then(|p| p.claude_account.as_ref());
        let brought = self.bring_over(session, self.account_dir(account));
        self.close_history(window, cx);
        match brought {
            Ok(()) => self.type_into(pane, &format!("{line}\r"), window, cx),
            Err(error) => self.show_notice("Couldn't resume the session".into(), error, cx),
        }
    }

    pub(super) fn copy_resume_command(&mut self, session: &SessionRef, cx: &mut Context<Self>) {
        let Some(command) = resume_command(session.agent, &session.id) else {
            return;
        };
        // A session from another account resumes only under that account's folder.
        let account = session
            .transcript
            .as_deref()
            .and_then(account_of)
            .filter(|account| Some(*account) != self.sessions.default_account().as_deref())
            .map(|account| account.to_string_lossy().into_owned());
        if let Err(error) = self.check_folder(&session.cwd) {
            self.show_notice("Couldn't copy the command".into(), error, cx);
            return;
        }
        let line = copied_line(&session.cwd, account.as_deref(), &command, cfg!(windows));
        cx.write_to_clipboard(ClipboardItem::new_string(line));
        let id = session.id.clone();
        let Some(sheet) = &mut self.sheet else {
            return;
        };
        sheet.copied = Some(id.clone());
        sheet.reset_copied = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED).await;
            this.update(cx, |this, cx| {
                if let Some(sheet) = &mut this.sheet
                    && sheet.copied.as_ref() == Some(&id)
                {
                    sheet.copied = None;
                    cx.notify_workspace();
                }
            })
            .ok();
        }));
        cx.notify_workspace();
    }

    /// Resumes or forks a session in a new tab, and closes the sheet.
    pub(super) fn start_session(
        &mut self,
        session: &SessionRef,
        fork: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_history(window, cx);
        if let Err(error) = self.launch_session(session, fork, window, cx) {
            let title = if fork {
                "Couldn't fork the session"
            } else {
                "Couldn't resume the session"
            };
            self.show_notice(title.into(), error, cx);
        }
    }

    /// The sheet over the right side of the window, or nothing while it is closed.
    pub(super) fn sheet_layer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sheet = self.sheet.as_ref()?;
        let query = sheet.field.read(cx).text.clone();
        let filtered =
            !query.trim().is_empty() || sheet.branch.is_some() || sheet.since != Since::Any;
        let header = self.history_header(sheet, cx);
        let body: AnyElement = match &sheet.results {
            None => skeleton(),
            Some(results) if results.sessions.is_empty() => empty(
                if filtered { "No session matches" } else { "No past sessions yet" },
                if filtered {
                    "Every word has to appear in the session. Try fewer words, another branch or a longer time."
                } else if sheet.all {
                    "Sessions you run with Claude Code or OpenCode show up here."
                } else {
                    "Sessions you run in this project show up here."
                }
                .to_owned(),
            ),
            Some(results) => self.session_list(sheet, results, &terms(&query), cx),
        };
        let (backdrop, panel) = ui::sheet("history", "Past sessions", &sheet.focus);
        // The backdrop and the sheet each fade on their own, as the desktop's: the backdrop over 150ms, the sheet over
        // 200ms as it slides.
        let phase = motion::phase();
        let sheet_panel = |panel| motion::sheet_panel(panel, phase);
        Some(motion::sheet_backdrop(
            backdrop
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.close_history(window, cx)),
                )
                .child(sheet_panel(
                    panel
                        .children(ui::spot(|| "history-sheet".into()))
                        .trap_tab(&sheet.focus)
                        // Escape from a button the sheet's field doesn't have the keys for.
                        .on_escape(cx.listener(|this, _: &KeyDownEvent, window, cx| {
                            this.escape_history(window, cx)
                        }))
                        .child(header)
                        .child(
                            div()
                                .id("history-list")
                                .min_h_0()
                                .flex_1()
                                .overflow_y_scroll()
                                .child(body),
                        )
                        .child(ui::sheet_corner(
                            ui::icon_button("close-history", Icon::X, "Close", ButtonSize::Sm)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.close_history(window, cx)
                                })),
                        )),
                )),
            ui::backdrop_color(),
            phase,
        ))
    }

    /// The sheet's top: its heading, this project or every one, the search field, and the time and branch filters.
    fn history_header(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let project = self
            .projects
            .iter()
            .find(|project| project.path == self.config.project);
        let project_name = project.map_or("this project", |project| project.name.as_str());
        let loading = sheet.results.as_ref().is_some_and(|r| r.opencode_loading || r.semantic_loading);
        let description = if sheet.all {
            "Claude Code and OpenCode sessions in every project.".to_owned()
        } else {
            format!("Claude Code and OpenCode sessions in {project_name}.")
        };
        let scope = ui::segmented([
            ui::segment("history-project", "This project", !sheet.all).on_click(cx.listener(
                |this, _, _, cx| {
                    this.refine_history(|sheet| (sheet.all, sheet.branch) = (false, None), cx)
                },
            )),
            ui::segment("history-all", "All projects", sheet.all).on_click(cx.listener(
                |this, _, _, cx| {
                    this.refine_history(|sheet| (sheet.all, sheet.branch) = (true, None), cx)
                },
            )),
        ])
        .children(ui::spot(|| "history-scope".into()));
        let searching = (sheet.searching || loading) && sheet.results.is_some();
        let search = ui::search_box(
            sheet.field.clone(),
            searching.then(|| ui::status_dot(AgentState::Working).into_any_element()),
        );
        let since = ui::segmented(Since::ALL.map(|since| {
            ui::segment(
                SharedString::from(format!("history-since-{since:?}")),
                since.label(),
                sheet.since == since,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.refine_history(|sheet| sheet.since = since, cx)
            }))
        }));
        ui::sheet_header("Past sessions", description)
            .child(scope.self_start())
            .child(search)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(since)
                    .child(self.branch_picker(sheet, cx)),
            )
    }

    /// The branch filter: its button, and the branches of the listed sessions while its menu is open.
    fn branch_picker(&self, sheet: &Sheet, cx: &mut Context<Self>) -> Div {
        let branches = sheet
            .results
            .as_ref()
            .map(|r| r.branches.as_slice())
            .unwrap_or(&[]);
        let open = sheet.menu == Some(Menu::Branch);
        div()
            .relative()
            .min_w_0()
            .child(note_press(
                div()
                    .id("history-branch")
                    .relative()
                    .children(ui::spot(|| "history-branch".into()))
                    .role(Role::ComboBox)
                    .aria_label("Branch")
                    .h(px(28.0))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .hover(|style| {
                        crate::ui::material::hovered(style)
                            .text_color(rgb(theme::foreground()))
                    })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let was_open = was_open("history-branch", open, cx);
                        if let Some(sheet) = &mut this.sheet {
                            sheet.menu = (!was_open).then_some(Menu::Branch);
                        }
                        cx.notify_workspace();
                    }))
                    .child(icon(Icon::GitBranch, 14.0, theme::muted_foreground()))
                    .child(
                        div().min_w_0().max_w(px(200.0)).truncate().child(
                            sheet
                                .branch
                                .clone()
                                .unwrap_or_else(|| "All branches".into()),
                        ),
                    )
                    .child(icon(Icon::ChevronDown, 14.0, theme::muted_foreground())),
                "history-branch",
                open,
            ))
            .when(open, |slot| {
                let choose =
                    |id: SharedString, label: String, chosen: Option<String>, selected: bool| {
                        ui::select_item(id, label, selected).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let chosen = chosen.clone();
                                this.refine_history(move |sheet| sheet.branch = chosen, cx)
                            },
                        ))
                    };
                let mut items = vec![
                    choose(
                        "history-branch-all".into(),
                        "All branches".into(),
                        None,
                        sheet.branch.is_none(),
                    )
                    .into_any_element(),
                ];
                items.extend(branches.iter().enumerate().map(|(index, name)| {
                    choose(
                        SharedString::from(format!("history-branch-{index}")),
                        name.clone(),
                        Some(name.clone()),
                        sheet.branch.as_ref() == Some(name),
                    )
                    .into_any_element()
                }));
                slot.child(menu_below(
                    ui::select_menu(items)
                        .children(ui::spot(|| "history-branch-menu".into()))
                        .mt(px(0.0))
                        .max_h(px(320.0))
                        .overflow_y_hidden()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            if let Some(sheet) = &mut this.sheet {
                                sheet.menu = None;
                            }
                            cx.notify_workspace();
                        })),
                ))
            })
    }

    /// The sessions found, then how many of how many are shown and "Show more" when there are more.
    fn session_list(
        &self,
        sheet: &Sheet,
        results: &Results,
        words: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let now = now_ms();
        let live: Vec<&str> = self
            .agents
            .values()
            .filter_map(|agent| agent.session_id.as_deref())
            .collect();
        let mut rows: Vec<AnyElement> = results
            .sessions
            .iter()
            .enumerate()
            .map(|(at, hit)| {
                let running = live.contains(&hit.id.as_str());
                let account = sheet.accounts.get(at).cloned().flatten();
                self.session_row(sheet, at, hit, account, now, words, running, cx)
            })
            .collect();
        if results.total > results.sessions.len() {
            rows.push(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .text_size(px(12.0))
                    .text_color(rgb(theme::muted_foreground()))
                    .child(format!(
                        "Showing {} of {}",
                        results.sessions.len(),
                        results.total
                    ))
                    .child(
                        ui::button(
                            "history-more-sessions",
                            "Show more",
                            Variant::Ghost,
                            false,
                            "Show more",
                        )
                        .h(px(28.0))
                        .text_size(px(12.0))
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(sheet) = &mut this.sheet {
                                sheet.limit += PAGE;
                            }
                            this.search_history(cx);
                        })),
                    )
                    .into_any_element(),
            );
        }
        ui::sheet_list().children(rows).into_any_element()
    }

    /// One session: its agent and title, the account it ran under unless that's the default one, what matched, when and
    /// where it ran, and Resume and its menu, which show while the pointer is over it or the menu is open.
    #[allow(clippy::too_many_arguments)]
    fn session_row(
        &self,
        sheet: &Sheet,
        at: usize,
        hit: &Hit,
        account: Option<SharedString>,
        now: u64,
        words: &[String],
        running: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let session = self.session_of(hit);
        let launchable = session.is_some();
        let title = hit_title(hit);
        let detail: Option<AnyElement> = match hit.snippets.first() {
            Some(snippet) => Some(snippet_text(snippet, hit.agent, words)),
            None => under_title(hit).map(|prompt| muted_lines(one_line(prompt)).into_any_element()),
        };
        let meta = session_meta(hit, now, &self.config.project.to_string_lossy(), sheet.all);
        let menu_open = sheet.menu == Some(Menu::Session(hit.id.clone()));
        let copied = sheet.copied.as_ref() == Some(&hit.id);
        let group = SharedString::from(format!("session-{at}"));
        // A project's thread, under the chat that started it: its mark lines up with that chat's title.
        let nested = sheet.nested.get(at).copied().unwrap_or(false);
        div()
            .id(("history-session", at))
            .children(ui::spot(|| format!("history-row-{at}")))
            .group(group.clone())
            .relative()
            .when(nested, |row| row.ml(AGENT_MARK_INDENT))
            .flex()
            .items_start()
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .hover(|style| crate::ui::material::hovered(style))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(AGENT_MARK_GAP)
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .child(agent_mark(hit.agent))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .children(ui::spot(|| format!("history-title-{at}")))
                                    .child(title),
                            )
                            // Capped, so a long account name is cut before the title is: the sheet is a fixed width.
                            .children(account.map(|name| {
                                super::agent_list::account_badge(name)
                                    .max_w(px(120.0))
                                    .children(ui::spot(|| format!("history-account-{at}")))
                            })),
                    )
                    .children(detail.map(|detail| div().pl(AGENT_MARK_INDENT).child(detail)))
                    .child(
                        div()
                            .mt(px(2.0))
                            .pl(AGENT_MARK_INDENT)
                            .truncate()
                            .children(ui::spot(|| format!("history-meta-{at}")))
                            .text_size(px(12.0))
                            .text_color(rgb(theme::muted_foreground()))
                            .child(meta),
                    ),
            )
            .child(
                // Over the row's right end instead of beside the text: hidden until hover, it still took 220 points and
                // cut long titles short with room to spare. The sheet's own fill keeps the title from showing through.
                // The sheet's fill with the row's hover over it, so the buttons sit on the row's own colour: a rounded
                // pill of the bare sheet fill read as a dark patch on the hovered row.
                div()
                    .absolute()
                    .top(px(8.0))
                    .right(px(8.0))
                    .rounded(px(8.0))
                    .bg(rgba(theme::palette().popover))
                    .opacity(if menu_open { 1.0 } else { 0.0 })
                    .group_hover(group.clone(), |style| style.opacity(1.0))
                    .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .pl(px(4.0))
                    .rounded(px(8.0))
                    .group_hover(group, |style| crate::ui::material::hovered(style))
                    .child({
                        let session = session.clone();
                        let disabled = running || !launchable;
                        let button = ui::button(
                            ("history-resume", at),
                            if running { "Running" } else { "Resume" },
                            if running {
                                Variant::Ghost
                            } else {
                                Variant::Secondary
                            },
                            disabled,
                            if running { "Running" } else { "Resume" },
                        )
                        .h(px(28.0))
                        .px(px(12.0))
                        .rounded_full()
                        .text_size(px(12.0));
                        if let (false, Some(session)) = (disabled, session) {
                            button.on_click(cx.listener(move |this, _, window, cx| {
                                if this.page_resumes(&session) {
                                    this.resume_in_page(&session, window, cx)
                                } else {
                                    this.start_session(&session, false, window, cx)
                                }
                            }))
                        } else {
                            button
                        }
                    })
                    .child(
                        note_press(
                            ui::icon_button(
                                ("history-more", at),
                                Icon::Ellipsis,
                                "More for this session",
                                ButtonSize::Sm,
                            ),
                            ("history-more", at),
                            menu_open,
                        )
                        .on_click({
                            let id = hit.id.clone();
                            cx.listener(move |this, _, _, cx| {
                                let was_open = was_open(("history-more", at), menu_open, cx);
                                if let Some(sheet) = &mut this.sheet {
                                    sheet.menu = (!was_open).then_some(Menu::Session(id.clone()));
                                }
                                cx.notify_workspace();
                            })
                        }),
                    )
                    .when(menu_open, |slot| {
                        slot.child(self.session_menu(at, session, copied, self.prompt_pane(), cx))
                    }),
                    ),
            )
            .into_any_element()
    }

    /// A session's "more" menu: resume in the focused pane, fork, copy the command.
    fn session_menu(
        &self,
        at: usize,
        session: Option<SessionRef>,
        copied: bool,
        prompt: Result<usize, &'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let can_fork = session
            .as_ref()
            .is_some_and(|s| fork_command(s.agent, &s.id).is_some());
        // The page that opened the sheet is "this tab" for its own sessions; else the focused terminal is.
        let in_page = session.as_ref().is_some_and(|s| self.page_resumes(s));
        let here = session.clone().filter(|_| in_page || prompt.is_ok());
        let mut items = vec![
            menu_item(
                ("history-here", at),
                if in_page { Icon::MessageSquareText } else { Icon::SquareTerminal },
                "Resume in this tab",
                prompt.err().filter(|_| session.is_some() && !in_page),
                here.is_none(),
            )
            .when_some(here, |item, session| {
                item.on_click(cx.listener(move |this, _, window, cx| {
                    if in_page {
                        this.resume_in_page(&session, window, cx)
                    } else {
                        this.resume_here(&session, window, cx)
                    }
                }))
            })
            .into_any_element(),
        ];
        // One for each view that can continue it, like the Claude chat for a Claude session.
        let views = session.as_ref().map(|s| self.resume_views(s.agent)).unwrap_or_default();
        for (n, (plugin, view, title)) in views.into_iter().enumerate() {
            items.push(
                menu_item(
                    ("history-view", at * 100 + n),
                    Icon::MessageSquareText,
                    format!("Resume in {title}"),
                    None,
                    false,
                )
                .when_some(session.clone(), |item, session| {
                    item.on_click(cx.listener(move |this, _, window, cx| {
                        this.resume_in_view(&session, &plugin, &view, window, cx)
                    }))
                })
                .into_any_element(),
            );
        }
        if can_fork {
            items.push(
                menu_item(
                    ("history-fork", at),
                    Icon::GitFork,
                    "Fork into a new session",
                    None,
                    false,
                )
                .when_some(session.clone(), |item, session| {
                    item.on_click(cx.listener(move |this, _, window, cx| {
                        this.start_session(&session, true, window, cx)
                    }))
                })
                .into_any_element(),
            );
        }
        items.push(
            menu_item(
                ("history-copy", at),
                if copied { Icon::Check } else { Icon::Copy },
                if copied {
                    "Copied"
                } else {
                    "Copy resume command"
                },
                None,
                session.is_none(),
            )
            .when_some(session, |item, session| {
                item.on_click(
                    cx.listener(move |this, _, _, cx| this.copy_resume_command(&session, cx)),
                )
            })
            .into_any_element(),
        );
        menu_below(
            ui::select_menu(items)
                .mt(px(0.0))
                .w(px(220.0))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    if let Some(sheet) = &mut this.sheet {
                        sheet.menu = None;
                    }
                    cx.notify_workspace();
                })),
        )
    }
}

/// A menu drawn above everything, 4pt under the box it sits in, or over it without room there, with its right edge on
/// that box's.
fn menu_below(menu: impl IntoElement) -> AnyElement {
    popup_on_parent(menu).align(Align::End).priority(0).layer()
}

/// One line of a session's menu. `note` says why it is off.
fn menu_item(
    id: impl Into<gpui::ElementId>,
    glyph: Icon,
    label: impl Into<SharedString>,
    note: Option<&'static str>,
    disabled: bool,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .min_h(px(32.0))
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .text_size(px(13.0))
        .when(disabled, |item| item.opacity(0.5))
        .when(!disabled, |item| {
            item.cursor_pointer()
                .hover(|style| crate::ui::material::hovered(style))
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(icon(glyph, 16.0, theme::muted_foreground()))
        .child(div().flex_none().child(label))
        .children(note.map(|note| {
            div()
                .min_w_0()
                .flex_1()
                .truncate()
                .text_size(px(11.0))
                .text_color(rgb(theme::muted_foreground()))
                .child(note)
        }))
}

/// The agent's mark beside a session's name: Claude's spark in its orange, OpenCode's frame.
/// The agent mark's size and the gap after it in a row's title line: what the detail and meta lines are set in by, so
/// they start under the title's text rather than under the mark.
const AGENT_MARK_SIZE: f32 = 12.0;
const AGENT_MARK_GAP: Pixels = px(6.0);
const AGENT_MARK_INDENT: Pixels = px(AGENT_MARK_SIZE + 6.0);

fn agent_mark(agent: Agent) -> impl IntoElement {
    let (glyph, color) = crate::icons::provider_mark(match agent {
        Agent::Claude => "claude",
        Agent::OpenCode => "opencode",
    })
    .expect("a provider mark");
    icon(glyph, AGENT_MARK_SIZE, color)
}

fn muted_lines(content: impl IntoElement) -> Div {
    div()
        .text_size(px(12.0))
        .text_color(rgb(theme::muted_foreground()))
        .line_clamp(2)
        .child(content)
}

/// What matched in a session: who said it, then the words, with the searched ones marked.
fn snippet_text(snippet: &Snippet, agent: Agent, words: &[String]) -> AnyElement {
    let speaker = match (snippet.role, agent) {
        (Speaker::User, _) => "You",
        (Speaker::Assistant, Agent::Claude) => "Claude",
        (Speaker::Assistant, Agent::OpenCode) => "OpenCode",
        (Speaker::File, _) => "Edited",
    };
    let prefix = format!("{speaker}: ");
    let body = one_line(&snippet.text);
    let text = format!("{prefix}{body}");
    let fade = HighlightStyle {
        color: Some(rgba(theme::foreground() << 8 | 0xb3).into()),
        ..Default::default()
    };
    let mark = HighlightStyle {
        color: Some(rgb(theme::foreground()).into()),
        background_color: Some(rgba(ui::search_mark()).into()),
        ..Default::default()
    };
    let marks = highlights(&body, words)
        .into_iter()
        .map(|range| (range.start + prefix.len()..range.end + prefix.len(), mark));
    let runs = std::iter::once((0..prefix.len(), fade)).chain(marks);
    muted_lines(StyledText::new(text).with_highlights(runs)).into_any_element()
}

/// The sheet's empty and error states: an icon, what happened, and what to do about it.
fn empty(title: &'static str, description: String) -> AnyElement {
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.0))
        .px(px(32.0))
        .py(px(64.0))
        .text_center()
        .child(
            div()
                .size(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(10.0))
                .bg(rgba(0xffffff0d))
                .child(icon(Icon::SearchX, 18.0, theme::foreground())),
        )
        .child(
            div()
                .mt(px(6.0))
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .child(title),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme::muted_foreground()))
                .child(description),
        )
        .into_any_element()
}

/// Rows of grey bars while the first search reads the transcripts.
fn skeleton() -> AnyElement {
    div()
        .id("history-reading")
        .role(Role::Group)
        .aria_label("Reading transcripts")
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(px(8.0))
        .children((0..6).map(|row| {
            let bar = |height: f32, width: f32, alpha: u32| {
                div()
                    .h(px(height))
                    .w(relative(width))
                    .rounded(px(4.0))
                    .bg(rgba(0xffffff00 | alpha))
            };
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(10.0))
                .child(bar(16.0, 0.5 + ((row * 29) % 40) as f32 / 100.0, 0x0f))
                .child(bar(12.0, 0.7 + ((row * 17) % 25) as f32 / 100.0, 0x0a))
                .child(bar(12.0, 0.25, 0x0a))
        }))
        .into_any_element()
}

/// The first prompt under a session's name, unless the name is that prompt: a session run from Claude chat has no title of
/// Claude Code's own, only the name Wings gave it, and showed no first prompt under it.
fn under_title(hit: &Hit) -> Option<&str> {
    hit.title.as_ref().or(hit.name.as_ref()).and(hit.first_prompt.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_continued_with_its_agents_own_command() {
        let claude = "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d";
        assert_eq!(
            resume_command(Agent::Claude, claude).as_deref(),
            Some("claude --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d")
        );
        assert_eq!(
            fork_command(Agent::Claude, claude).as_deref(),
            Some("claude --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d --fork-session")
        );
        assert_eq!(
            resume_command(Agent::OpenCode, "ses_01HZabcdefgh").as_deref(),
            Some("opencode --session ses_01HZabcdefgh")
        );
        assert_eq!(fork_command(Agent::OpenCode, "ses_01HZabcdefgh"), None);
    }

    /// The desktop's `resumeLine` cases in `resume.test.ts`.
    #[test]
    fn a_restored_pane_resumes_with_the_flags_its_session_started_with() {
        use crate::saved::{SavedSession, SessionKind};
        let session = |kind, id: &str, args: &[&str]| SavedSession {
            kind,
            id: id.into(),
            args: args.iter().map(ToString::to_string).collect(),
            name: None,
            launcher: None,
        };
        let claude = "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d";
        assert_eq!(
            resume_line(&session(
                SessionKind::Claude,
                claude,
                &[
                    "--model",
                    "opus",
                    "--append-system-prompt",
                    "say \"hi\", don't ask"
                ]
            ))
            .as_deref(),
            Some(
                "claude --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d --model opus --append-system-prompt \
                 'say \"hi\", don'\\''t ask'\r"
            )
        );
        // A flag that would press a key keeps every flag out.
        assert_eq!(
            resume_line(&session(
                SessionKind::Claude,
                claude,
                &["--model", "opus\r"]
            ))
            .as_deref(),
            Some("claude --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d\r")
        );
        // OpenCode takes no start flags.
        assert_eq!(
            resume_line(&session(
                SessionKind::Opencode,
                "ses_01HZabcdefgh",
                &["--x"]
            ))
            .as_deref(),
            Some("opencode --session ses_01HZabcdefgh\r")
        );
        assert_eq!(
            resume_line(&session(SessionKind::Claude, "$(id)", &[])),
            None
        );
    }

    /// A Claude Code session nobody wrote to has no transcript, and `claude --resume` says it can't find it.
    #[test]
    fn a_restored_claude_session_with_no_transcript_starts_a_new_one_with_its_flags() {
        use crate::saved::{SavedSession, SessionKind};
        let id = "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d";
        let session = |kind, id: &str| SavedSession {
            kind,
            id: id.into(),
            args: vec!["--model".into(), "opus".into()],
            name: None,
            launcher: None,
        };
        let account =
            std::env::temp_dir().join(format!("wings-restore-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&account);
        std::fs::create_dir_all(account.join("projects/-tmp-acme")).unwrap();
        let claude = session(SessionKind::Claude, id);
        assert_eq!(
            restore_line(&claude, Some(&account)).as_deref(),
            Some("claude --model opus\r")
        );
        std::fs::write(
            account.join(format!("projects/-tmp-acme/{id}.jsonl")),
            "{}\n",
        )
        .unwrap();
        assert_eq!(
            restore_line(&claude, Some(&account)),
            resume_line(&claude),
            "a session with a transcript resumes"
        );
        // Without an account to look in, and for OpenCode, which keeps no such file, it resumes as before.
        let _ = std::fs::remove_dir_all(&account);
        assert_eq!(restore_line(&claude, None), resume_line(&claude));
        let opencode = session(SessionKind::Opencode, "ses_01HZabcdefgh");
        assert_eq!(
            restore_line(&opencode, Some(&account)),
            resume_line(&opencode)
        );
        // An id a shell could run something from still types nothing.
        assert_eq!(
            restore_line(&session(SessionKind::Claude, "$(id)"), Some(&account)),
            None
        );
    }

    /// An agent started through a wrapper like `claude-rtk` comes back through it, so it keeps what the wrapper set.
    #[test]
    fn a_session_started_through_a_wrapper_resumes_through_it() {
        use crate::saved::{SavedSession, SessionKind};
        let id = "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d";
        let session = |launcher: &str| SavedSession {
            kind: SessionKind::Claude,
            id: id.into(),
            args: vec!["--model".into(), "opus".into()],
            name: None,
            launcher: Some(launcher.into()),
        };
        assert_eq!(
            resume_line(&session("claude-rtk")).as_deref(),
            Some("claude-rtk --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d --model opus\r")
        );
        let account =
            std::env::temp_dir().join(format!("wings-wrapper-line-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&account);
        std::fs::create_dir_all(account.join("projects")).unwrap();
        assert_eq!(
            restore_line(&session("claude-rtk"), Some(&account)).as_deref(),
            Some("claude-rtk --model opus\r"),
            "a session with no transcript starts again through the wrapper"
        );
        let _ = std::fs::remove_dir_all(&account);
        // A name that would press a key, or run more than a command, isn't typed as it is.
        assert_eq!(
            resume_line(&session("claude-rtk\r")).as_deref(),
            Some("claude --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d --model opus\r")
        );
        assert_eq!(
            resume_line(&session("x; rm -rf ~")).as_deref(),
            Some("'x; rm -rf ~' --resume 0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d --model opus\r")
        );
    }

    #[test]
    fn an_id_that_a_shell_could_run_something_from_is_refused() {
        for id in [
            "",
            "x; rm -rf ~",
            "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d\r",
            "$(id)",
        ] {
            assert_eq!(resume_command(Agent::Claude, id), None, "{id:?}");
            assert_eq!(resume_command(Agent::OpenCode, id), None, "{id:?}");
        }
        assert_eq!(resume_command(Agent::OpenCode, "ses_short"), None);
        assert!(!typeable("/tmp/a\nrm -rf ~"));
        assert!(typeable("/tmp/acme web"));
    }

    #[test]
    fn times_read_like_the_desktops() {
        let now = 1_000_000_000_000;
        let minutes = |n: u64| now - n * 60_000;
        assert_eq!(ago(now, now), "just now");
        assert_eq!(ago(now, minutes(1)), "1 minute ago");
        assert_eq!(ago(now, minutes(5)), "5 minutes ago");
        assert_eq!(ago(now, minutes(60)), "1 hour ago");
        assert_eq!(ago(now, minutes(3 * 60)), "3 hours ago");
        assert_eq!(ago(now, minutes(24 * 60)), "yesterday");
        assert_eq!(ago(now, minutes(5 * 24 * 60)), "5 days ago");
    }

    #[test]
    fn a_named_session_shows_its_first_prompt_under_the_name_and_an_unnamed_one_does_not_repeat_it() {
        let hit = |title: Option<&str>, name: Option<&str>| Hit {
            id: "s1".into(),
            agent: Agent::Claude,
            cwd: None,
            title: title.map(Into::into),
            first_prompt: Some("Continue this issue".into()),
            git_branch: None,
            last_active_ms: 0,
            last_active: None,
            messages: 1,
            matches: 0,
            snippets: Vec::new(),
            name: name.map(Into::into),
            transcript: None,
        };
        assert_eq!(under_title(&hit(Some("Fix the login"), None)), Some("Continue this issue"));
        // Named by Wings, as a session run from Claude chat is.
        assert_eq!(under_title(&hit(None, Some("Analyze idle redraw causes"))), Some("Continue this issue"));
        // The first prompt is already its title.
        assert_eq!(under_title(&hit(None, None)), None);
    }

    #[test]
    fn a_sessions_line_says_when_where_and_how_many_messages_matched() {
        let now = 1_000_000_000_000;
        let hit = |cwd: Option<&str>, branch: Option<&str>, matches| Hit {
            id: "0b8e7c1a-3d2f-4a5b-9c6d-7e8f9a0b1c2d".into(),
            agent: Agent::Claude,
            cwd: cwd.map(Into::into),
            title: None,
            first_prompt: None,
            git_branch: branch.map(Into::into),
            last_active_ms: now - 5 * 60_000,
            last_active: None,
            messages: 4,
            matches,
            snippets: Vec::new(),
            name: None,
            transcript: None,
        };
        let project = "/work/acme-web";
        let meta =
            |cwd, branch, matches, all| session_meta(&hit(cwd, branch, matches), now, project, all);
        // The project's own folder, or none, goes unsaid; one matching message too.
        assert_eq!(
            meta(Some(project), Some("main"), 1, false),
            "5 minutes ago on main"
        );
        assert_eq!(meta(None, None, 0, true), "5 minutes ago");
        // A folder inside the project by its path from there, except over every project.
        let inside = Some("/work/acme-web/packages/ui");
        assert_eq!(meta(inside, None, 0, false), "5 minutes ago in packages/ui");
        assert_eq!(meta(inside, None, 0, true), "5 minutes ago in ui");
        // Any other folder by its last part, even one whose name starts with the project's.
        assert_eq!(
            meta(Some("/work/acme-web-login"), None, 0, false),
            "5 minutes ago in acme-web-login"
        );
        assert_eq!(
            meta(Some("/work/acme-api/"), Some("release-2"), 3, false),
            "5 minutes ago on release-2 in acme-api · 3 matching messages"
        );
    }

    #[test]
    fn the_searched_words_are_marked_wherever_they_are() {
        let words = terms("Login \"fix the\"");
        let text = "Fix the LOGIN redirect, then fix the login test";
        let marked: Vec<_> = highlights(text, &words)
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(marked, ["Fix the", "LOGIN", "fix the", "login"]);
        assert!(highlights(text, &terms("")).is_empty());
    }

    #[test]
    fn a_typed_line_reaches_only_a_shell_that_reads_it() {
        assert!(reads_typed_lines("zsh", false).is_ok() && reads_typed_lines("claude", false).is_err());
        assert!(reads_typed_lines("pwsh", true).is_ok() && reads_typed_lines("powershell", true).is_ok());
        // cmd takes the `&` in `cd 'C:\a & calc'` as its own, and Git Bash knows none of PowerShell's words.
        for program in ["cmd", "bash", "claude", ""] {
            assert!(reads_typed_lines(program, true).is_err(), "{program}");
        }
    }

    #[test]
    fn a_windows_pane_gets_lines_power_shell_reads() {
        use crate::saved::{SavedSession, SessionKind};
        let id = "0f8a1c52-3b6d-4e0f-9a47-2c1d5e7f8a90";
        let session = SavedSession {
            kind: SessionKind::Claude,
            id: id.into(),
            args: vec!["--add-dir".into(), "my docs".into(), "it's; calc".into()],
            name: None,
            launcher: Some(r"C:\Program Files\claude.cmd".into()),
        };
        assert_eq!(
            resume_line_in(&session, true).unwrap(),
            format!(r"& 'C:\Program Files\claude.cmd' --resume {id} --add-dir 'my docs' 'it''s; calc'") + "\r"
        );
        // A folder's name stays inside its quotes, whichever of PowerShell's quotes it holds.
        assert_eq!(
            in_folder("C:\\a[1]\\x'; calc; \u{2019}", "claude\r", true),
            "Set-Location -LiteralPath 'C:\\a[1]\\x''; calc; \u{2019}\u{2019}'; if ($?) { claude }\r"
        );
        assert_eq!(
            copied_line(r"C:\w", Some(r"C:\Users\me\.claude work"), "claude", true),
            r"Set-Location -LiteralPath 'C:\w'; if ($?) { $env:CLAUDE_CONFIG_DIR='C:\Users\me\.claude work'; claude }"
        );
        assert_eq!(
            copied_line("/w", Some("/a b"), "claude", false),
            "cd /w && CLAUDE_CONFIG_DIR='/a b' claude"
        );
    }
}

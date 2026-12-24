//! The Schedules tab: what is waiting for you, the saved entries with what each does next and last did, and the form to add
//! or change one. It reads the saved entries itself and asks main for every change.

use crate::{
    STATE,
    assigned::{AssignedTicket, DEFAULT_MIN_FREE_GB, DEFAULT_PROMPT, Project, Waiting, Watch, WatchDraft, WATCH_NAME, describe_check, home_project, started_elsewhere, state_options, title_wanted},
    page_ask::{ask, ask_quiet, busy, clear_error, error},
    schedule::{Agent, DAYS, DAY_NUMBERS, Draft, EVERY_HOURS, Run, RunIn, Schedule, Session, When, describe_moment, describe_next, describe_once_next, next_run},
    store::{Unasked, read_schedules, read_unasked, read_watches},
    view::{RESUME, RUN_NOW, busy_button, button, field, field_group, icon_button, small_badge, textarea},
    worktree_setup::{WorktreeSetup, include_text, worktree_change},
};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};
use wings_plugin::{
    format::ago,
    git, host, messages, poll,
    task::spawn,
    ui::{Choice, Combobox, Entry, Node, card, column_page, checkbox, chip, chips, combobox, confirm, disclosure, empty, entry, error_state, icons, list, list_row, loading, muted, notice, page, row, rows_card, section, select, setting_toggle, slot, stack, text, text_input, title, toolbar},
};

/// How often "in 2 h" is worked out again.
const CLOCK_MS: u32 = 30_000;
const REFS: [&str; 4] = ["for-each-ref", "--format=%(refname:short)", "refs/heads", "refs/remotes/origin"];

/// The ticket a notification's Start button asked for, and how starting it went.
struct Inbox {
    entry: String,
    ticket: String,
    status: InboxStatus,
}

enum InboxStatus {
    Starting,
    Started,
    Failed(String),
}

/// What the tab shows: the list, a new entry's form, or the form of the schedule or "assigned" entry with this id.
#[derive(Clone, PartialEq)]
enum Editing {
    List,
    New,
    Entry(String),
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Schedule,
    Assigned,
}

/// How a schedule's timing is picked on the form.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Daily,
    Every,
    Once,
}

/// What the form holds. Both kinds keep their fields here, so a new entry that tries the other kind and comes back finds what it typed.
struct Form {
    kind: Kind,
    name: String,
    project_id: String,
    agent: Agent,
    run_in: RunIn,
    /// The session a wake-up call messages, which the form keeps as it is.
    wakes: Option<Session>,
    prompt: String,
    mode: Mode,
    hours: i64,
    date: String,
    time: String,
    days: Vec<i64>,
    template: String,
    min_free: String,
    states: Option<Vec<String>>,
    prefixes: String,
    base: String,
    agents_start: bool,
    branches: Vec<String>,
    /// The project's worktree setting, loaded for the project picked.
    loaded: Option<(String, WorktreeSetup)>,
    include_field: String,
    setup_field: String,
    /// Goes up with each load: an older one that finds a later number drops out.
    loads: u64,
}

impl Form {
    fn new(schedule: Option<&Schedule>, watch: Option<&Watch>, projects: &[Project], here: Option<&str>) -> Self {
        let when = schedule.map(|s| &s.when);
        Form {
            kind: if watch.is_some() { Kind::Assigned } else { Kind::Schedule },
            name: schedule.map(|s| s.name.clone()).or_else(|| watch.and_then(|w| w.name.clone())).unwrap_or_default(),
            project_id: schedule.map(|s| s.project_id.clone()).or_else(|| watch.map(|w| w.project_id.clone())).or_else(|| here.map(str::to_owned)).or_else(|| projects.first().map(|p| p.id.clone())).unwrap_or_default(),
            agent: schedule.map(|s| s.agent).or_else(|| watch.map(|w| w.agent)).unwrap_or(Agent::Claude),
            run_in: schedule.map_or(RunIn::Terminal, |s| s.run_in),
            wakes: schedule.and_then(|s| s.wakes.clone()),
            prompt: schedule.map(|s| s.prompt.clone()).unwrap_or_default(),
            mode: match when {
                Some(When::Every { .. }) => Mode::Every,
                Some(When::Once { .. }) => Mode::Once,
                _ => Mode::Daily,
            },
            hours: if let Some(When::Every { hours }) = when { *hours } else { 24 },
            date: if let Some(When::Once { date, .. }) = when { date.clone() } else { String::new() },
            time: match when {
                Some(When::Daily { time, .. } | When::Once { time, .. }) => time.clone(),
                _ => "09:00".into(),
            },
            days: if let Some(When::Daily { days, .. }) = when { days.clone() } else { vec![1, 2, 3, 4, 5] },
            template: watch.map_or_else(|| DEFAULT_PROMPT.to_owned(), |w| w.prompt.clone()),
            min_free: watch.map_or(DEFAULT_MIN_FREE_GB, |w| w.min_free_gb).to_string(),
            states: watch.and_then(|w| w.states.clone()),
            prefixes: watch.and_then(|w| w.prefixes.clone()).unwrap_or_default().join(", "),
            base: watch.and_then(|w| w.base.clone()).unwrap_or_default(),
            agents_start: watch.is_some_and(|w| w.agents_start),
            branches: Vec::new(),
            loaded: None,
            include_field: String::new(),
            setup_field: String::new(),
            loads: 0,
        }
    }
}

struct Page {
    schedules: Vec<Schedule>,
    watches: Vec<Watch>,
    /// Where agents add and change schedules without asking.
    unasked: Unasked,
    /// None until Wings has listed them.
    projects: Option<Vec<Project>>,
    /// Why the entries couldn't be read.
    load_error: Option<String>,
    /// The projects each entry's tickets can start in, from main.
    targets: HashMap<String, Vec<(String, String)>>,
    sign_in_code: Option<String>,
    /// The project the tab is in: the page shows its entries, until you ask for all.
    here: Option<String>,
    everywhere: bool,
    /// The entry a notification sent you here for: its waiting tickets come first.
    focus_watch: Option<String>,
    inbox: Option<Inbox>,
    editing: Editing,
    deleting: Option<String>,
    checking: Option<String>,
    /// The ticket whose Start menu is open: the entry's id and the ticket's.
    menu: Option<(String, String)>,
    form: Form,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page {
        schedules: Vec::new(), watches: Vec::new(), unasked: Unasked::default(), projects: None, load_error: None, targets: HashMap::new(), sign_in_code: None, here: None, everywhere: false,
        focus_watch: None, inbox: None, editing: Editing::List, deleting: None, checking: None, menu: None, form: Form::new(None, None, &[], None),
    });
}

fn with<T>(change: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with(|page| change(&mut page.borrow_mut()))
}

fn name_of_project(projects: &[Project], id: &str) -> String {
    projects.iter().find(|p| p.id == id).map_or_else(|| "Missing project".to_owned(), |p| p.name.clone())
}

// ---------- loading ----------

/// Reads the saved entries again.
fn reload() {
    let read = read_schedules().and_then(|schedules| Ok((schedules, read_watches()?, read_unasked()?)));
    with(|p| match read {
        Ok((schedules, watches, unasked)) => (p.schedules, p.watches, p.unasked, p.load_error) = (schedules, watches, unasked, None),
        Err(error) => p.load_error = Some(error),
    });
}

/// What main told: the projects each entry can start in, and a sign-in that is running.
fn hear(state: &Value) {
    with(|p| {
        p.targets = state["targets"].as_object().map(|map| map.iter().map(|(id, list)| (id.clone(), list.as_array().map(|list| list.iter().map(|t| (t["id"].as_str().unwrap_or_default().to_owned(), t["name"].as_str().unwrap_or_default().to_owned())).collect()).unwrap_or_default())).collect()).unwrap_or_default();
        p.sign_in_code = state["signInCode"].as_str().map(str::to_owned);
    });
    reload();
}

/// Loads the branches and the worktree setting of the project the form is on, while it is an "assigned" entry's form.
fn load_form_data() {
    let Some((loads, project)) = with(|p| {
        p.form.loads += 1;
        p.form.loaded = None;
        (p.form.kind == Kind::Assigned && !p.form.project_id.is_empty()).then(|| (p.form.loads, p.projects.iter().flatten().find(|x| x.id == p.form.project_id).cloned().unwrap_or(Project { id: p.form.project_id.clone(), name: String::new(), path: String::new(), parent: None })))
    }) else {
        return;
    };
    let id = project.id.clone();
    spawn(async move {
        let refs = if project.path.is_empty() { String::new() } else { git::ok(&project.path, &REFS).await.unwrap_or_default() };
        let branches: Vec<String> = refs.lines().filter(|b| !b.is_empty() && *b != "origin" && *b != "origin/HEAD").map(str::to_owned).collect();
        with(|p| {
            if p.form.loads == loads {
                p.form.branches = branches;
            }
        });
    });
    spawn(async move {
        let Ok(setup) = host::worktree_setup(Some(&id)).await else {
            return;
        };
        let setup = WorktreeSetup::from_json(&setup);
        with(|p| {
            if p.form.loads == loads {
                (p.form.include_field, p.form.setup_field) = (include_text(&setup), setup.setup.clone().unwrap_or_default());
                p.form.loaded = Some((id, setup));
            }
        });
    });
}

/// Opens the form on an entry, or on a new one, or goes back to the list, without the last action's error.
fn edit(editing: Editing) {
    clear_error();
    with(|p| {
        let schedule = if let Editing::Entry(id) = &editing { p.schedules.iter().find(|s| s.id == *id).cloned() } else { None };
        let watch = if let Editing::Entry(id) = &editing { p.watches.iter().find(|w| w.id == *id).cloned() } else { None };
        p.form = Form::new(schedule.as_ref(), watch.as_ref(), p.projects.as_deref().unwrap_or_default(), p.here.as_deref());
        p.editing = editing;
    });
    load_form_data();
}

fn go_back() {
    clear_error();
    with(|p| p.editing = Editing::List);
}

// ---------- the form ----------

fn save() {
    let sent = with(|p| {
        let f = &p.form;
        let editing = if let Editing::Entry(id) = &p.editing { Some(id.clone()) } else { None };
        if f.kind == Kind::Schedule {
            let when = match f.mode {
                Mode::Daily => When::Daily { time: f.time.clone(), days: f.days.clone() },
                Mode::Every => When::Every { hours: f.hours },
                Mode::Once => When::Once { date: f.date.trim().to_owned(), time: f.time.clone() },
            };
            let draft = Draft { name: f.name.clone(), project_id: f.project_id.clone(), agent: f.agent, run_in: f.run_in, wakes: f.wakes.clone(), prompt: f.prompt.clone(), when };
            return ("save", json!({ "entry": editing, "draft": draft.to_json() }));
        }
        let moved = p.watches.iter().find(|w| Some(&w.id) == editing.as_ref()).is_some_and(|w| w.project_id != f.project_id);
        let min_free = f.min_free.trim().parse::<f64>().unwrap_or(if f.min_free.trim().is_empty() { 0.0 } else { f64::NAN });
        let draft = WatchDraft {
            name: Some(f.name.clone()),
            project_id: f.project_id.clone(),
            agent: f.agent,
            prompt: f.template.clone(),
            min_free_gb: min_free,
            // Another project has other states, so it picks its own at its first check.
            states: if moved { None } else { f.states.clone() },
            prefixes: f.prefixes.split(',').map(|prefix| prefix.trim().to_owned()).collect(),
            base: Some(f.base.clone()),
            agents_start: f.agents_start,
        };
        let mut args = json!({ "entry": editing, "draft": draft.to_json() });
        if let Some((project, setup)) = &f.loaded
            && let Some(change) = worktree_change(setup, &f.include_field, &f.setup_field)
        {
            args["worktree"] = json!({ "projectId": project, "change": change.to_json() });
        }
        ("saveWatch", args)
    });
    ask(sent.0, sent.1, go_back);
}

fn agent_chips(f: &Form) -> Node {
    chips("Agent", &[("claude", Agent::Claude.label()), ("opencode", Agent::OpenCode.label())], f.agent.id(), |value| with(|p| p.form.agent = Agent::from_id(value).unwrap_or(Agent::Claude))).segmented()
}

fn schedule_fields(f: &Form) -> Vec<Node> {
    let hours: Vec<(String, String)> = EVERY_HOURS.iter().map(|h| (h.to_string(), if *h == 1 { "1 hour".to_owned() } else { format!("{h} hours") })).collect();
    let time = field("Time", None, text_input("Time", &f.time, |time| with(|p| p.form.time = time)).prop("type", "time"));
    let when = if f.mode == Mode::Once {
        row().prop("gap", "l").prop("wrap", true).prop("align", "start").child(field("Date", Some("Year, month, day, like 2026-12-16. It runs once, then stays in the list.".into()), text_input("Date", &f.date, |date| with(|p| p.form.date = date)).prop("placeholder", "2026-12-16").prop("maxLength", 10))).child(time)
    } else if f.mode == Mode::Daily {
        row().prop("gap", "l").prop("wrap", true).prop("align", "start").child(time).child(field_group(
            "Days",
            None,
            row().prop("gap", "s").prop("wrap", true).children(DAYS.iter().zip(DAY_NUMBERS).map(|(label, number)| {
                // A tinted button while the day is on, an outlined one while it is off: an off chip has no box of its own and
                // read as a label beside the tinted ones.
                let on = f.days.contains(&number);
                Node::new("Button")
                    .prop("variant", if on { "secondary" } else { "outline" })
                    .prop("size", "sm")
                    .prop("label", format!("{label}, {}", if on { "on" } else { "off" }))
                    .on("onClick", move |_| {
                        with(|p| {
                            if let Some(at) = p.form.days.iter().position(|d| *d == number) {
                                p.form.days.remove(at);
                            } else {
                                p.form.days.push(number);
                            }
                        })
                    })
                    .text(*label)
                    .key(*label)
            })),
        ))
    } else {
        row().child(field("Every", None, select("Every", &hours, &f.hours.to_string(), |hours| with(|p| p.form.hours = hours.parse().unwrap_or(24)))))
    };
    let prompt = if let Some(session) = &f.wakes {
        field("Message", Some(format!("What {} is told, up to 7 KB. It goes to that session while it is open, and never starts another.", session.label())), textarea("Message", &f.prompt, 4, false, |prompt| with(|p| p.form.prompt = prompt)))
    } else {
        field("Prompt", Some(if f.run_in.for_agent(f.agent) == RunIn::Chat { "What the agent is asked to do, up to 20,000 characters. It goes in as you wrote it.".into() } else { "What the agent is asked to do, up to 4 KB. It goes in as one line: line breaks become spaces.".into() }), textarea("Prompt", &f.prompt, 4, false, |prompt| with(|p| p.form.prompt = prompt)))
    };
    let mut fields = vec![
        prompt,
        field_group(
            "When",
            None,
            stack().prop("gap", "m").child(chips(
                "When",
                &[("daily", "At a time of day"), ("every", "Every few hours"), ("once", "On a date")],
                match f.mode {
                    Mode::Daily => "daily",
                    Mode::Every => "every",
                    Mode::Once => "once",
                },
                |mode| {
                    with(|p| {
                        p.form.mode = match mode {
                            "every" => Mode::Every,
                            "once" => Mode::Once,
                            _ => Mode::Daily,
                        }
                    })
                },
            ).segmented()).child(when),
        ),
    ];
    // The chat is Claude Code's: another agent has nothing to choose.
    if f.agent == Agent::Claude && f.wakes.is_none() {
        fields.insert(
            1,
            field_group(
                "Run in",
                Some("A terminal runs claude with the prompt. A chat opens the run as a tab that starts with it. If the chat plugin is off, it falls back to a terminal.".into()),
                chips("Run in", &[("terminal", "Terminal"), ("chat", "Chat")], f.run_in.id(), |value| with(|p| p.form.run_in = RunIn::from_id(Some(value)))).segmented(),
            ),
        );
    }
    fields
}

fn watch_fields(f: &Form, watch: Option<&Watch>) -> Vec<Node> {
    let state_names = watch.map_or_else(Vec::new, |w| state_options(f.states.as_deref(), w.tickets.as_deref()));
    let states_hint = if state_names.is_empty() {
        "The states show up after the first check. Wings then picks the ones that mean nobody has started: Open on GitHub and GitLab, and New, To Do, Ready for Development and the like on Azure DevOps."
    } else {
        "Tickets in other states are listed but not asked about. A ticket is asked about once, and one that moves into these states later is asked about then. Leave all off to ask about every state."
    };
    let states = row().prop("gap", "s").prop("wrap", true).children(state_names.iter().map(|name| {
        let toggled = name.clone();
        chip(name.as_str(), f.states.as_ref().is_some_and(|states| states.contains(name)), move || {
            with(|p| {
                let mut states = p.form.states.take().unwrap_or_default();
                if let Some(at) = states.iter().position(|s| *s == toggled) {
                    states.remove(at);
                } else {
                    states.push(toggled.clone());
                }
                p.form.states = Some(states);
            })
        })
        .key(name.clone())
    }));
    let include_hint = format!(
        "One pattern per line, .gitignore syntax: only files the repo ignores are copied, and a line starting with ! leaves files out. They are copied, not linked, so leave big folders out.{}",
        if f.loaded.as_ref().is_some_and(|(_, setup)| setup.has_include_file) { " This repo has a .worktreeinclude, so that file is used and this list is ignored." } else { "" }
    );
    let waiting = f.loaded.is_none();
    let base = combobox(
        Combobox { label: "Start branches from", placeholder: "The default branch", value: f.base.clone(), query: None, options: f.branches.iter().map(|b| Choice { value: b.clone(), label: b.clone(), detail: None }).collect(), empty: "No matches.", auto_focus: false },
        |typed| {
            if let Some(typed) = typed {
                with(|p| p.form.base = typed);
            }
        },
        |picked| with(|p| p.form.base = picked.to_owned()),
    );
    let mut include = Node::new("Textarea").prop("label", "Copy into new worktrees").prop("value", f.include_field.as_str()).prop("rows", 6).on("onChange", |event| with(|p| p.form.include_field = event["value"].as_str().unwrap_or_default().to_owned()));
    let mut setup = text_input("Setup command", &f.setup_field, |setup| with(|p| p.form.setup_field = setup)).prop("placeholder", "pnpm install");
    if waiting {
        include = include.prop("disabled", true);
        setup = setup.prop("disabled", true);
    }
    vec![
        field("Prompt", Some("Sent to the agent as one line. {id}, {title} and {url} become the ticket's number, title and link.".into()), textarea("Prompt", &f.template, 4, false, |template| with(|p| p.form.template = template))),
        field("Keep free", Some("In GB. Wings won't make the worktree when the disk it goes on has less room than this.".into()), text_input("Keep free", &f.min_free, |min_free| with(|p| p.form.min_free = min_free))),
        field_group("Ask about tickets in these states", Some(states_hint.into()), states),
        field("Start branches from", Some("Pick one of this project's branches or type one, like origin/develop. Empty starts from the repo's default branch.".into()), base),
        field(
            "Only titles starting with",
            Some("Optional, separated by commas, like FE or BE. Other tickets are listed as for another project and not asked about. Empty asks about every title.".into()),
            text_input("Only titles starting with", &f.prefixes, |prefixes| with(|p| p.form.prefixes = prefixes)).prop("placeholder", "FE, BE").prop("maxLength", 200),
        ),
        stack().prop("gap", "s").child(checkbox("Agents can start tickets without asking", f.agents_start, |on| with(|p| p.form.agents_start = on))).child(muted("An agent's start tool then makes the worktree and opens the agent without a dialog.").prop("size", "field")),
        field_group(
            "New worktrees",
            Some("The project's own settings, shared with Worktree setup in the sidebar: a change here changes it there too.".into()),
            stack().prop("gap", "m").child(field("Copy into new worktrees", Some(include_hint), include)).child(field("Setup command", Some("One shell line, like pnpm install. It runs in the new worktree before the agent starts, and the agent starts once it succeeds.".into()), setup)),
        ),
        notice("info", "Wings asks the project's Azure DevOps, GitHub or GitLab what is assigned to you every 5 minutes, using its origin remote. You are asked first: nothing starts until you press Start."),
    ]
}

fn form_view(p: &Page) -> Node {
    let f = &p.form;
    let projects = p.projects.as_deref().unwrap_or_default();
    let (schedule, watch) = match &p.editing {
        Editing::Entry(id) => (p.schedules.iter().find(|s| s.id == *id), p.watches.iter().find(|w| w.id == *id)),
        _ => (None, None),
    };
    let existing = schedule.is_some() || watch.is_some();
    let options: Vec<(String, String)> = projects.iter().map(|x| (x.id.clone(), x.name.clone())).collect();
    let mut fields: Vec<Node> = Vec::new();
    if !existing {
        fields.push(field_group(
            "Start an agent",
            None,
            chips("Start an agent", &[("schedule", "On a schedule"), ("assigned", "When something is assigned to me")], if f.kind == Kind::Schedule { "schedule" } else { "assigned" }, |kind| {
                with(|p| p.form.kind = if kind == "assigned" { Kind::Assigned } else { Kind::Schedule });
                load_form_data();
            })
            .segmented(),
        ));
    }
    fields.push(field(
        "Name",
        Some(if f.kind == Kind::Schedule { "Optional. Without one, the list shows the start of the prompt.".to_owned() } else { format!("Optional. Without one, the list says \"{WATCH_NAME}\".") }),
        text_input("Name", &f.name, |name| with(|p| p.form.name = name)).prop("maxLength", 80).prop("placeholder", if f.kind == Kind::Schedule { "Morning review" } else { "Frontend tickets" }),
    ));
    // A wake-up call goes to its session, whatever project and agent that is.
    let place = f.wakes.is_none().then(|| {
        row()
            .prop("gap", "l")
            .prop("wrap", true)
            .prop("align", "start")
            .child(field("Project", None, select("Project", &options, &f.project_id, |id| {
                with(|p| p.form.project_id = id.to_owned());
                load_form_data();
            })))
            .child(field("Agent", None, agent_chips(f)))
    });
    fields.extend(place);
    fields.extend(if f.kind == Kind::Schedule { schedule_fields(f) } else { watch_fields(f, watch) });
    if projects.is_empty() {
        fields.push(notice("warn", "Add a project in Wings first. An entry runs inside one."));
    }
    if let Some(message) = error() {
        fields.push(notice("danger", message));
    }
    fields.push(
        row()
            .prop("gap", "m")
            .prop("wrap", true)
            .child(busy_button(if existing { "Save" } else { "Add entry" }, "default", None, None, busy(), projects.is_empty(), save))
            .child(button("Cancel", "ghost", None, None, false, go_back)),
    );
    card().child(stack().prop("gap", "l").children(fields))
}

// ---------- the list ----------

/// A saved entry's row: its name, Paused while it is, then its project, agent and `what` starts it and `lines` under it,
/// with `actions` at its end. `below`, like a watch's tickets, goes under the lines.
fn entry_row(key: String, enabled: bool, name: &str, project: &str, agent: Agent, what: &str, lines: Vec<Node>, actions: Vec<Node>, below: Option<Node>) -> Node {
    let detail = stack()
        .prop("gap", "xs")
        .child(muted(format!("{project} · {} · {what}", agent.label())).prop("size", "small"))
        .children(lines)
        .maybe(below);
    entry(Entry {
        lead: None,
        title: row().prop("gap", "m").prop("wrap", true).child(title(name).prop("truncate", true)).maybe((!enabled).then(|| small_badge("Paused", None, None))),
        detail: Some(detail),
        trailing: Some(row().prop("gap", "xs").prop("align", "center").children(actions)),
    })
    .key(key)
}

/// An entry's Edit, Pause or Resume, and Delete buttons, which name it `label` to a screen reader and as a tooltip.
fn entry_actions(id: &str, enabled: bool, label: &str, working: bool, toggle: &'static str) -> Vec<Node> {
    let (edit_id, toggle_id, delete_id) = (id.to_owned(), id.to_owned(), id.to_owned());
    vec![
        icon_button(&format!("Edit {label}"), &icons::PENCIL, false, move || edit(Editing::Entry(edit_id.clone()))),
        icon_button(&format!("{} {label}", if enabled { "Pause" } else { "Resume" }), if enabled { &icons::PAUSE } else { &RESUME }, working, move || ask(toggle, json!({ "entry": toggle_id }), || {})),
        icon_button(&format!("Delete {label}"), &icons::TRASH, false, move || with(|p| p.deleting = Some(delete_id.clone()))),
    ]
}

fn ago_text(prefix: &str, at: i64, now: i64) -> Node {
    muted(format!("{prefix}{}", ago(at as f64, now as f64))).prop("size", "small")
}

fn last_run(run: Option<&Run>, now: i64, prefix: &str, done: &str) -> Node {
    let Some(run) = run else {
        return muted("Not run yet").prop("size", "small");
    };
    run_line(run, ago_text(prefix, run.at, now), done)
}

/// `label` for a run, with how it went: `done` when it did.
fn run_line(run: &Run, label: Node, done: &str) -> Node {
    row()
        .prop("gap", "s")
        .prop("wrap", true)
        .child(label)
        .child(if run.ok { small_badge(done, Some("success"), None) } else { small_badge("Failed", Some("danger"), None) })
        .maybe(run.error.as_ref().map(|error| text(error.clone()).prop("tone", if run.ok { "muted" } else { "danger" }).prop("size", "small")))
}

fn schedule_item(s: &Schedule, project: &str, now: i64, working: bool) -> Node {
    let name = s.title();
    let next = next_run(s);
    let run_id = s.id.clone();
    let mut actions = vec![icon_button(&format!("Run {name} now"), &RUN_NOW, working, move || ask("runNow", json!({ "entry": run_id }), || {}))];
    actions.extend(entry_actions(&s.id, s.enabled, &name, working, "toggle"));
    let once = matches!(s.when, When::Once { .. });
    let done = if s.wakes.is_some() { "Sent" } else { "Started" };
    let lines = if once && next.is_none() {
        // A single run that has started is done for good: the list keeps it to show it ran.
        vec![s.last_run.as_ref().map_or_else(|| muted("Did not run").prop("size", "small"), |run| run_line(run, muted(format!("Ran {}", describe_moment(run.at))).prop("size", "small"), done))]
    } else {
        let when = match next {
            _ if !s.enabled => "Next run when resumed".to_owned(),
            Some(at) if once => format!("Runs {}", describe_once_next(at, now)),
            Some(at) => format!("Next run {}", describe_next(at, now)),
            None => "No day picked".to_owned(),
        };
        vec![text(when).prop("size", "small"), last_run(s.last_run.as_ref(), now, "Last run ", done)]
    };
    entry_row(s.id.clone(), s.enabled, &name, project, s.agent, &s.what(), lines, actions, None)
}

fn ticket_row(w: &Watch, t: &AssignedTicket, p: &Page, working: bool, now: i64) -> Node {
    let started_at = w.started.iter().find(|(id, _)| *id == t.ticket.id).map(|(_, at)| *at);
    let asked = w.asks(t);
    let elsewhere = started_elsewhere(t);
    let label = if started_at.is_some() { "Start again" } else if asked && elsewhere.is_none() { "Start" } else { "Start anyway" };
    let variant = if label == "Start" { "secondary" } else { "outline" };
    let force = !asked || elsewhere.is_some() || started_at.is_some();
    let start = {
        let (entry, ticket) = (w.id.clone(), t.ticket.id.clone());
        move |project: Option<String>| ask("startTicket", json!({ "entry": entry, "ticket": ticket, "force": force, "projectId": project }), || {})
    };
    let targets = p.targets.get(&w.id).cloned().unwrap_or_default();
    let title_ok = title_wanted(w.prefixes.as_deref(), &t.ticket.title);
    let url = t.ticket.url.clone();
    let start_control = if targets.len() > 1 {
        let open = p.menu.as_ref() == Some(&(w.id.clone(), t.ticket.id.clone()));
        let key = (w.id.clone(), t.ticket.id.clone());
        let mut menu = stack().prop("gap", "xs").child(button(label, variant, Some("sm"), Some(format!("{label} {}", t.ticket.title)), working, move || with(|p| p.menu = if open { None } else { Some(key.clone()) })));
        if open {
            menu = menu.children(targets.iter().map(|(id, name)| {
                let (start, project, key) = (start.clone(), id.clone(), id.clone());
                button(&format!("In {name}"), "ghost", None, None, false, move || {
                    with(|p| p.menu = None);
                    start(Some(project.clone()));
                })
                .key(key)
            }));
        }
        menu
    } else {
        button(label, variant, Some("sm"), Some(format!("{label} {}", t.ticket.title)), working, move || start(None))
    };
    let badge = if asked { small_badge(&t.state, None, Some("secondary")) } else { small_badge(&if title_ok { format!("Not asked: {}", t.state) } else { "Other project".to_owned() }, None, Some("outline")) };
    list_row(
        t.ticket.id.clone(),
        row()
            .prop("gap", "m")
            .prop("justify", "between")
            .prop("wrap", true)
            .prop("grow", true)
            .child(
                stack()
                    .prop("gap", "xs")
                    .prop("grow", true)
                    .child(Node::new("Text").prop("tone", if asked { "default" } else { "muted" }).prop("truncate", true).text(t.ticket.title.as_str()))
                    .child(muted(format!("#{}{}", t.ticket.id, t.kind.as_ref().map_or(String::new(), |kind| format!(" · {kind}")))).prop("size", "small"))
                    .maybe(elsewhere.map(|started| muted(format!("Started: {started}")).prop("size", "small").prop("truncate", true))),
            )
            .child(
                row()
                    .prop("gap", "s")
                    .prop("wrap", true)
                    .prop("align", "start")
                    .child(badge)
                    .child(icon_button(&format!("Open {}", t.ticket.title), &icons::EXTERNAL_LINK, false, move || host::open_url(&url)))
                    .maybe(started_at.map(|at| ago_text("Started ", at, now)))
                    .child(start_control),
            ),
    )
}

fn watch_item(w: &Watch, p: &Page, now: i64, working: bool) -> Node {
    let project = name_of_project(p.projects.as_deref().unwrap_or_default(), &w.project_id);
    let check = w.last_check.as_ref();
    let label = format!("{} in {project}", w.title());
    let unsupported = w.source == Some(crate::assigned::Source::Unsupported);
    let failed = check.is_some_and(|c| !c.ok);
    let mut actions: Vec<Node> = Vec::new();
    if w.enabled && check.and_then(|c| c.problem) == Some(crate::assigned::Problem::SignedOut) {
        let id = w.id.clone();
        actions.push(button("Sign in", "secondary", Some("sm"), Some(format!("Sign in for {label}")), working, move || ask("signIn", json!({ "entry": id }), || {})));
    }
    if w.enabled && check.and_then(|c| c.problem) == Some(crate::assigned::Problem::Missing) {
        let id = w.id.clone();
        actions.push(button("Install", "secondary", Some("sm"), Some(format!("Install the CLI for {label}")), working, move || ask("install", json!({ "entry": id }), || {})));
    }
    if w.enabled && !unsupported {
        let id = w.id.clone();
        actions.push(icon_button(
            &format!("{} {label} {}", if failed { "Try" } else { "Check" }, if failed { "again" } else { "now" }),
            &icons::ROTATE_CW,
            p.checking.as_deref() == Some(w.id.as_str()) || working,
            move || {
                with(|p| p.checking = Some(id.clone()));
                ask("checkWatch", json!({ "entry": id }), || with(|p| p.checking = None));
            },
        ));
    }
    actions.extend(entry_actions(&w.id, w.enabled, &label, working, "toggleWatch"));
    let tickets = w.tickets.as_deref().unwrap_or_default();
    let below = (!tickets.is_empty()).then(|| disclosure(format!("Assigned to you ({})", tickets.len()), list().children(tickets.iter().map(|t| ticket_row(w, t, p, working, now)))));
    let mut lines: Vec<Node> = Vec::new();
    if w.enabled {
        lines.push(
            row()
                .prop("gap", "s")
                .prop("wrap", true)
                .maybe(check.filter(|_| !unsupported).map(|c| ago_text("Checked ", c.at, now)))
                .child(text(describe_check(check, w.source.as_ref())).prop("size", "small").prop("tone", if failed { "danger" } else { "default" })),
        );
    } else {
        lines.push(text("Not looking while paused").prop("size", "small"));
    }
    if !w.waiting.is_empty() {
        lines.push(text(if w.waiting.len() == 1 { "1 ticket is waiting for you".to_owned() } else { format!("{} tickets are waiting for you", w.waiting.len()) }).prop("size", "small"));
    }
    if w.last_run.is_some() {
        lines.push(last_run(w.last_run.as_ref(), now, "Last started ", "Started"));
    }
    entry_row(w.id.clone(), w.enabled, w.title(), &project, w.agent, w.source.as_ref().map_or("Checking the remote", |source| source.label()), lines, actions, below)
}

fn waiting_item(w: &Watch, ticket: &Waiting, project: &str, working: bool) -> Node {
    let (start, dismiss) = ((w.id.clone(), ticket.ticket.id.clone()), (w.id.clone(), ticket.ticket.id.clone()));
    let url = ticket.ticket.url.clone();
    entry(Entry {
        lead: None,
        title: title(ticket.ticket.title.as_str()).prop("truncate", true),
        detail: Some(
            stack()
                .prop("gap", "xs")
                .child(muted(format!("#{} · {project} · {}", ticket.ticket.id, w.agent.label())).prop("size", "small"))
                .child(muted("Starts a new worktree on a feature branch and opens the agent in it.").prop("size", "small")),
        ),
        trailing: Some(
            row()
                .prop("gap", "xs")
                .prop("align", "center")
                .child(icon_button(&format!("Open {}", ticket.ticket.title), &icons::EXTERNAL_LINK, false, move || host::open_url(&url)))
                .child(busy_button("Start", "secondary", Some("sm"), Some(format!("Start {}", ticket.ticket.title)), working, false, move || ask("startTicket", json!({ "entry": start.0, "ticket": start.1 }), || {})))
                .child(icon_button(&format!("Dismiss {}", ticket.ticket.title), &icons::CLOSE, working, move || ask("dismissWaiting", json!({ "entry": dismiss.0, "ticket": dismiss.1 }), || {}))),
        ),
    })
    .key(format!("{}:{}", w.id, ticket.ticket.id))
}

/// A ticket's title from what the entry waits on or listed, else its number.
fn ticket_title(w: Option<&Watch>, id: &str) -> String {
    w.and_then(|w| w.waiting.iter().find(|t| t.ticket.id == id).map(|t| t.ticket.title.clone()).or_else(|| w.tickets.iter().flatten().find(|t| t.ticket.id == id).map(|t| t.ticket.title.clone()))).unwrap_or_else(|| format!("#{id}"))
}

fn list_view(p: &Page, now: i64) -> Node {
    let projects = p.projects.as_deref().unwrap_or_default();
    let working = busy();
    let in_scope = |project_id: &str, id: &str| p.everywhere || p.here.is_none() || p.here.as_deref() == Some(project_id) || p.focus_watch.as_deref() == Some(id);
    let schedules: Vec<&Schedule> = p.schedules.iter().filter(|s| in_scope(&s.project_id, &s.id)).collect();
    let watches: Vec<&Watch> = p.watches.iter().filter(|w| in_scope(&w.project_id, &w.id)).collect();
    let elsewhere = p.schedules.len() + p.watches.len() - schedules.len() - watches.len();
    let empty_list = schedules.is_empty() && watches.is_empty();
    let mut waiting: Vec<(&Watch, &Waiting)> = watches.iter().flat_map(|w| w.waiting.iter().map(move |t| (*w, t))).collect();
    waiting.sort_by_key(|(w, _)| p.focus_watch.as_deref() != Some(w.id.as_str()));

    let mut body: Vec<Node> = Vec::new();
    if let Some(message) = error() {
        body.push(notice("danger", message));
    }
    if let Some(message) = &p.load_error {
        body.push(notice("warn", message.clone()));
    }
    if let Some(inbox) = &p.inbox {
        let (tone, said) = match &inbox.status {
            InboxStatus::Failed(error) => ("danger", error.clone()),
            InboxStatus::Started => ("success", format!("Started {}.", ticket_title(watches.iter().find(|w| w.id == inbox.entry).copied(), &inbox.ticket))),
            InboxStatus::Starting => ("info", format!("Starting {}.", ticket_title(watches.iter().find(|w| w.id == inbox.entry).copied(), &inbox.ticket))),
        };
        body.push(notice(tone, said));
    }
    if let Some(code) = &p.sign_in_code {
        body.push(notice("info", format!("Your GitHub code is {code}. It is on your clipboard: paste it in the browser to finish signing in.")));
    }
    if let Some(id) = &p.deleting {
        let doomed_schedule = schedules.iter().find(|s| s.id == *id);
        if doomed_schedule.is_some() || watches.iter().any(|w| w.id == *id) {
            let delete = id.clone();
            let op = if doomed_schedule.is_some() { "remove" } else { "removeWatch" };
            body.push(confirm(
                format!("Delete {}?", doomed_schedule.map_or("this entry".to_owned(), |s| s.title())),
                [text(if doomed_schedule.is_some() { "It won't run again. Tabs it already started stay open." } else { "It stops watching, and what is waiting for you goes with it. Tabs it already started stay open." })],
                [
                    button("Delete", "destructive", None, None, working, move || ask(op, json!({ "entry": delete }), || with(|p| p.deleting = None))),
                    button("Cancel", "ghost", None, None, working, || with(|p| p.deleting = None)),
                ],
            ));
        }
    }
    if !waiting.is_empty() {
        body.push(
            section("Waiting for you", None, [rows_card(waiting.iter().map(|(w, ticket)| waiting_item(w, ticket, &name_of_project(projects, &w.project_id), working)))]),
        );
    }
    if empty_list {
        body.push(
            empty(
                if elsewhere > 0 { "Nothing set up for this project" } else { "Nothing set up yet" },
                "Pick a project and a prompt, and Wings starts the agent for you at the time you choose, or when a ticket is assigned to you. Wings has to be running.",
            )
            .child(slot("children", button("Add entry", "default", None, None, false, || edit(Editing::New)))),
        );
    } else {
        body.push(section("Entries", None, [rows_card(schedules.iter().map(|s| schedule_item(s, &name_of_project(projects, &s.project_id), now, working)).chain(watches.iter().map(|w| watch_item(w, p, now, working))))]));
    }
    body.push(section("Schedules from agents", None, [rows_card(unasked_rows(p))]));
    stack().prop("gap", "l").children(body)
}

/// The switches that let agents add and change schedules without the "Allow this?" dialog: the project the tab is in, each
/// other one that has it on while the page shows every project, and all of them at once, which makes the rest moot.
fn unasked_rows(p: &Page) -> Vec<Node> {
    let projects = p.projects.as_deref().unwrap_or_default();
    let home = p.here.as_deref().map(|here| home_project(projects, here));
    let shown = projects.iter().filter(|x| home == Some(x.id.as_str()) || ((p.everywhere || home.is_none()) && p.unasked.projects.contains(&x.id)));
    let mut rows: Vec<Node> = Vec::new();
    if !p.unasked.everywhere {
        rows.extend(shown.map(|x| {
            let id = x.id.clone();
            setting_toggle(
                &format!("Allow without asking in {}", x.name),
                "Agents add and change this project's schedules without showing you first. Each one then runs its prompt by itself.",
                p.unasked.covers(&x.id),
                move |on| ask("setUnasked", json!({ "project": id, "on": on }), || {}),
            )
            .key(x.id.clone())
        }));
    }
    rows.push(setting_toggle("Allow without asking in every project", "The same for all your projects, and the ones you add later.", p.unasked.everywhere, |on| ask("setUnasked", json!({ "on": on }), || {})).key("every project"));
    rows
}

fn toolbar_actions(p: &Page) -> Option<Node> {
    let projects_here = p.here.as_deref();
    let in_scope = |project_id: &str, id: &str| p.everywhere || projects_here.is_none() || projects_here == Some(project_id) || p.focus_watch.as_deref() == Some(id);
    let shown = p.schedules.iter().filter(|s| in_scope(&s.project_id, &s.id)).count() + p.watches.iter().filter(|w| in_scope(&w.project_id, &w.id)).count();
    let elsewhere = p.schedules.len() + p.watches.len() - shown;
    let scope = (projects_here.is_some() && (p.everywhere || elsewhere > 0)).then(|| {
        let everywhere = p.everywhere;
        button(&if everywhere { "This project".to_owned() } else { format!("All projects ({elsewhere} more)") }, "ghost", None, None, false, move || with(|p| p.everywhere = !everywhere))
    });
    (shown > 0 || scope.is_some()).then(|| row().prop("gap", "s").maybe(scope).prop("align", "center").maybe((shown > 0).then(|| icon_button("Add entry", &icons::PLUS, false, || edit(Editing::New)))))
}

fn view() -> Vec<Node> {
    PAGE.with(|state| {
        let p = &*state.borrow();
        let now = host::now() as i64;
        if p.projects.is_none() {
            return vec![match &p.load_error {
                Some(error) => page(toolbar("Schedules", None), vec![error_state("Couldn't load your schedules", error, None)]),
                None => page(toolbar("Schedules", None), vec![loading().text("Loading schedules")]),
            }];
        }
        if p.editing != Editing::List {
            let name = match &p.editing {
                Editing::Entry(id) => p.schedules.iter().find(|s| s.id == *id).map(|s| s.title()).or_else(|| p.watches.iter().find(|w| w.id == *id).map(|w| w.title().to_owned())).unwrap_or_else(|| "New entry".to_owned()),
                _ => "New entry".to_owned(),
            };
            let crumb = row().prop("gap", "s").prop("align", "center").child(button("← Schedules", "ghost", None, None, false, go_back)).child(text(name).prop("weight", "strong").prop("truncate", true));
            return vec![column_page(Node::new("Toolbar").child(slot("title", crumb)), vec![form_view(p)])];
        }
        vec![page(toolbar("Schedules", toolbar_actions(p)), vec![list_view(p, now)])]
    })
}

// ---------- starting ----------

/// What a notification's buttons opened the tab with: the entry to show first, and a ticket to start.
fn open_with(args: Option<Value>) {
    let args = args.unwrap_or(Value::Null);
    let waiting = args["waiting"].as_str().map(str::to_owned);
    let start = args["start"]["entry"].as_str().zip(args["start"]["ticket"].as_str()).map(|(entry, ticket)| (entry.to_owned(), ticket.to_owned()));
    with(|p| p.focus_watch = waiting.or_else(|| start.as_ref().map(|(entry, _)| entry.clone())));
    if let Some((entry, ticket)) = start {
        with(|p| p.inbox = Some(Inbox { entry: entry.clone(), ticket: ticket.clone(), status: InboxStatus::Starting }));
        let (e, t) = (entry.clone(), ticket.clone());
        ask_quiet("startTicket", json!({ "entry": entry, "ticket": ticket }), move |result| {
            with(|p| p.inbox = Some(Inbox { entry: e, ticket: t, status: match result { Ok(()) => InboxStatus::Started, Err(error) => InboxStatus::Failed(error) } }))
        });
    }
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    wings_plugin::run_filled(view);
    reload();
    host::on_projects(|list| {
        with(|p| p.projects = Some(Project::list(&Value::Array(list.to_vec()))));
        // A form that was waiting for its project's branches finds them.
        if with(|p| p.editing != Editing::List && p.form.loaded.is_none() && p.form.branches.is_empty()) {
            load_form_data();
        }
    });
    host::on("project", |_, project| with(|p| p.here = project["id"].as_str().map(str::to_owned)));
    // "in 2 h" is worked out again each time the page is built, which this makes happen.
    poll::while_focused(CLOCK_MS, false, || {});
    open_with(host::view_args());
    messages::want(STATE, hear);
}

#[cfg(test)]
mod tests {
    use super::*;
    use wings_plugin::ui::tree_json;

    fn fill() {
        let schedule = Schedule::from_json(&json!({ "id": "a1", "name": "Morning review", "projectId": "p", "agent": "claude", "prompt": "Check CI", "when": { "kind": "every", "hours": 6 }, "enabled": true, "anchor": 0 })).unwrap();
        let watch = Watch::from_json(&json!({
            "id": "w1", "name": "Frontend", "projectId": "p", "agent": "claude", "prompt": "x", "minFreeGb": 10, "enabled": false, "primed": true, "seen": [], "states": ["Open"],
            "waiting": [{ "id": "42", "title": "FE: coupon", "url": "https://x.test/42", "at": 1 }],
            "source": { "kind": "github", "host": "github.com", "path": "a/b" }, "tickets": [],
        }))
        .unwrap();
        with(|p| {
            p.projects = Some(vec![Project { id: "p".into(), name: "shop".into(), path: String::new(), parent: None }]);
            (p.schedules, p.watches) = (vec![schedule], vec![watch]);
            p.editing = Editing::List;
        });
    }

    /// The tree's icon buttons, by the name a screen reader and the tooltip give them.
    fn icon_buttons(tree: &Value, found: &mut Vec<String>) {
        if tree["type"] == "Button" && tree["props"]["size"] == "icon-sm" {
            assert_eq!(tree["props"]["label"], tree["props"]["title"], "an icon button's tooltip is its name");
            found.push(tree["props"]["label"].as_str().unwrap().to_owned());
        }
        for child in tree["children"].as_array().into_iter().flatten() {
            icon_buttons(child, found);
        }
    }

    #[test]
    fn the_list_is_sections_of_hairline_rows_with_icon_actions() {
        fill();
        let drawn = PAGE.with(|p| tree_json(list_view(&p.borrow(), 1_000)));
        let json = drawn.to_string();
        assert!(!json.contains(r#""type":"Heading""#), "a section is a small label, not a heading: {json}");
        assert_eq!(json.matches(r#""type":"Section""#).count(), 3, "{json}");
        assert_eq!(json.matches(r#""variant":"rows""#).count(), 3, "{json}");
        let mut icons = Vec::new();
        icon_buttons(&drawn, &mut icons);
        for name in ["Run Morning review now", "Edit Morning review", "Pause Morning review", "Delete Morning review", "Resume Frontend in shop", "Open FE: coupon", "Dismiss FE: coupon"] {
            assert!(icons.iter().any(|label| label == name), "{name} is an icon button: {icons:?}");
        }
        for text in ["Run now", "Pause", "Resume", "Edit", "Open", "Dismiss"] {
            assert!(!json.contains(&format!(r#""text":"{text}""#)), "{text} is no text button: {json}");
        }
    }

    #[test]
    fn the_switches_for_asking_are_the_tabs_project_and_every_project() {
        fill();
        let labels = |here: &str, everywhere: bool, unasked: Unasked| {
            with(|p| {
                let project = |id: &str, name: &str, parent: Option<&str>| Project { id: id.into(), name: name.into(), path: String::new(), parent: parent.map(str::to_owned) };
                p.projects = Some(vec![project("p", "shop", None), project("w", "shop-fix", Some("p")), project("q", "docs", None)]);
                (p.here, p.everywhere, p.unasked) = (Some(here.into()), everywhere, unasked);
            });
            PAGE.with(|p| {
                let rows = tree_json(stack().children(unasked_rows(&p.borrow())));
                let json = rows.to_string();
                ["shop-fix", "shop", "docs", "every project"].into_iter().filter(|name| json.contains(&format!(r#""text":"Allow without asking in {name}""#))).collect::<Vec<_>>()
            })
        };
        assert_eq!(labels("p", false, Unasked::default()), ["shop", "every project"]);
        assert_eq!(labels("w", false, Unasked::default()), ["shop", "every project"], "a worktree follows its project");
        let docs = Unasked { everywhere: false, projects: vec!["q".into()] };
        assert_eq!(labels("p", false, docs.clone()), ["shop", "every project"]);
        assert_eq!(labels("p", true, docs), ["shop", "docs", "every project"]);
        assert_eq!(labels("p", true, Unasked { everywhere: true, projects: vec!["q".into()] }), ["every project"]);
    }

    /// An off day had no box of its own and read as a label beside the tinted ones: every day is a button, outlined while off.
    #[test]
    fn every_day_is_a_button_outlined_while_off_and_tinted_while_on() {
        fill();
        with(|p| p.editing = Editing::New);
        let json = PAGE.with(|p| tree_json(form_view(&p.borrow()))).to_string();
        for (day, variant) in [("Fri", "secondary"), ("Sat", "outline"), ("Sun", "outline")] {
            assert!(json.contains(&format!(r#""label":"{day}, {}""#, if variant == "secondary" { "on" } else { "off" })) && json.contains(&format!(r#""variant":"{variant}""#)), "{day}: {json}");
        }
    }

    /// Run now and Resume sat side by side as near-identical triangles: Run now is a bolt.
    #[test]
    fn run_now_and_resume_are_drawn_with_different_icons() {
        assert_ne!(RUN_NOW[..], RESUME[..]);
        assert!(!RESUME.iter().any(|path| icons::PLAY.contains(path)) && !RUN_NOW.iter().any(|path| icons::PLAY.contains(path)));
    }

    #[test]
    fn adding_an_entry_is_a_plus_icon_button_in_the_header() {
        fill();
        let mut icons = Vec::new();
        icon_buttons(&tree_json(PAGE.with(|p| toolbar_actions(&p.borrow()).expect("the header's actions"))), &mut icons);
        assert_eq!(icons, ["Add entry"]);
    }

    #[test]
    fn the_forms_exclusive_choices_are_segmented_tracks_and_the_days_stay_toggles() {
        fill();
        with(|p| p.editing = Editing::New);
        let json = PAGE.with(|p| tree_json(form_view(&p.borrow()))).to_string();
        // Start an agent, Agent, Run in, When.
        assert_eq!(json.matches(r#""type":"Chips""#).count(), 4, "{json}");
        assert_eq!(json.matches(r#""segmented":true"#).count(), 4, "{json}");
    }

    #[test]
    fn the_edit_page_names_the_place_once_as_a_breadcrumb() {
        fill();
        with(|p| {
            p.editing = Editing::Entry("a1".into());
            p.form = Form::new(p.schedules.first(), None, p.projects.as_deref().unwrap_or_default(), None);
        });
        let json = tree_json(view().remove(0)).to_string();
        assert_eq!(json.matches("Schedules").count(), 1, "the page name is said once: {json}");
        assert!(json.contains("← Schedules") && json.contains("Morning review"), "{json}");
    }

    /// The form had only an agent's fields: saving one there would have made it start a new agent.
    #[test]
    fn a_wake_up_call_names_its_session_and_its_form_has_a_message_and_a_time_and_keeps_the_session() {
        fill();
        with(|p| {
            p.schedules[0].wakes = Some(Session { id: "s-1".into(), name: Some("Fix checkout".into()) });
            p.editing = Editing::Entry("a1".into());
            p.form = Form::new(p.schedules.first(), None, p.projects.as_deref().unwrap_or_default(), None);
        });
        let (list, form) = PAGE.with(|p| (tree_json(list_view(&p.borrow(), 1_000)).to_string(), tree_json(form_view(&p.borrow())).to_string()));
        assert!(list.contains("Wake-up call for \u{201c}Fix checkout\u{201d}"), "{list}");
        assert!(form.contains("\"Message\"") && !form.contains("\"Run in\"") && !form.contains("\"Agent\"") && !form.contains("\"Project\""), "{form}");
        assert!(with(|p| p.form.wakes.is_some()));
    }
}

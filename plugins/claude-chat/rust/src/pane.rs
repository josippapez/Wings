//! The pane docked beside the conversation: Changes, Tasks, Helpers, and the Session sections that used to sit in the side
//! panel's card. One is open at a time. The header's strip of buttons (`strip`) opens and shuts them, so the conversation and
//! the message box are never under one: where the page has no room for both the pane takes the page's place, and its close
//! button brings the conversation back (`view::chat_page`).
//!
//! The strip is one function on its own, so it can sit in the header or over the message box.

use wings_plugin::{
    format::{plural, truncate},
    ui::{self, Node, badge, button, card, chips, icon, icon_button, icons, muted, row, select, stack, text},
};

use crate::{
    chat::{self, Chat},
    code_view, diff_preview,
    diff_view::{self, Look},
    edits::relative,
    edits_view,
    session::{Item, Progress, Tool},
    view,
};

/// What the docked pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// What Claude changed in this session: a file at a time, the diff, Undo all and Keep.
    Changes,
    /// Claude's checklist.
    Tasks,
    /// The subagents Claude started: a card each, with its result.
    Helpers,
    /// The rest of what the side panel's card held: pull requests, blocked commands, background tasks, folders, mentions,
    /// the panes plugins opened.
    Session,
}

/// How wide the pane is by default, and widened (a stage for a big diff).
pub const NARROW: u32 = 400;
pub const WIDE: u32 = 640;
/// The least the conversation keeps beside the pane. The page has no room for both under `CHAT_LEAST` plus the pane.
pub const CHAT_LEAST: u32 = 360;
/// The widest and narrowest the pane's dragged edge can set it.
pub const MAX: u32 = 1000;
pub const MIN: u32 = 280;
/// The most files the Changes pane lists as tabs before it picks from a menu.
const TABS_UP_TO: usize = 3;
/// The most checklist lines the Tasks pane draws, and helpers the Helpers pane lists.
const TODOS_LISTED: usize = 60;
const HELPERS_LISTED: usize = 40;
/// How much of a helper's result its card shows.
const RESULT_CHARS: usize = 360;

/// Lucide's `diff`, `list-checks`' check in a circle, `maximize-2` and `undo-2`.
const DIFF: [&str; 3] = ["M12 3v14", "M5 10h14", "M5 21h14"];
const TASKS: [&str; 2] = ["M21.801 10A10 10 0 1 1 17 3.335", "m9 11 3 3L22 4"];
const MAXIMIZE: [&str; 4] = ["M15 3h6v6", "m21 3-7 7", "m3 21 7-7", "M9 21H3v-6"];
const UNDO: [&str; 2] = ["M9 14 4 9l5-5", "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"];

/// The pane that is open and has something to show: one whose content went (an undone chat, a cleared list) isn't drawn.
pub fn open(c: &Chat) -> Option<Pane> {
    c.pane.filter(|pane| has(c, *pane))
}

/// Whether `pane` has anything to show.
pub fn has(c: &Chat, pane: Pane) -> bool {
    match pane {
        Pane::Changes => chat::changes(c).is_some(),
        Pane::Tasks => !c.session.todos.is_empty(),
        Pane::Helpers => !helpers(c).is_empty(),
        Pane::Session => !view::session_sections(c).is_empty(),
    }
}

/// The subagents this session started, oldest first.
pub fn helpers(c: &Chat) -> Vec<&Tool> {
    c.session.items.iter().filter_map(|item| match item {
        Item::Tool(tool) if matches!(tool.name.as_str(), "Task" | "Agent") => Some(tool),
        _ => None,
    }).collect()
}

/// How wide the pane is.
pub fn width_of(c: &Chat) -> u32 {
    c.pane_width.unwrap_or(NARROW).clamp(MIN, MAX)
}

/// Whether the pane is the widened one.
pub fn widened(c: &Chat) -> bool {
    width_of(c) > NARROW
}

/// Whether the page has no room for the pane and the conversation both, so the pane takes the page's place.
pub fn replaces_chat(c: &Chat) -> bool {
    open(c).is_some() && c.pane_narrow == Some(true)
}

/// A header button: opens `pane`, or shuts it when it is the one open. Only one pane is ever open.
pub fn toggle(pane: Pane) {
    if pane == Pane::Changes {
        chat::check_edited_files();
    }
    chat::with(|c| {
        c.pane = if c.pane == Some(pane) { None } else { Some(pane) };
        c.usage_open = false;
    });
}

/// The pane's close button, and Keep.
pub fn close() {
    chat::with(|c| c.pane = None);
}

/// The widen button: 400 and 640 points.
pub fn widen() {
    chat::with(|c| c.pane_width = Some(if widened(c) { NARROW } else { WIDE }));
}

/// The pane's dragged edge was let go at `size`.
pub fn resized(size: u32) {
    chat::with(|c| c.pane_width = Some(size.clamp(MIN, MAX)));
}

/// The split round the pane says whether the page is too narrow for it beside the conversation.
pub fn set_narrow(narrow: bool) {
    chat::with(|c| c.pane_narrow = Some(narrow));
}

/// Opens the Changes pane, on `file` (as it is under the folder) when it is one of the changed files: the changes card's
/// Review button and its file rows.
pub fn open_changes(file: Option<&str>) {
    chat::check_edited_files();
    chat::with(|c| {
        if let Some(file) = file
            && let Some((turn, _)) = chat::changes(c)
            && let Some(at) = turn.files.iter().position(|changed| relative(&c.cwd, &changed.path) == file)
        {
            c.pane_file = at;
        }
        c.pane = Some(Pane::Changes);
        c.usage_open = false;
    });
}

/// The three buttons that open the panes, each only when it has something: what changed, how far the checklist is, how many
/// helpers there are. A ghost button 28 points tall, lit while its pane is open. `tight` keeps to icons and counts. None
/// when none has anything.
pub fn strip(c: &Chat, tight: bool) -> Option<Node> {
    let mut buttons: Vec<Node> = Vec::new();
    if let Some((turn, _)) = chat::changes(c) {
        let words = format!("{}, +{} −{}", plural(turn.files.len(), "file"), turn.added, turn.removed);
        let mut face = vec![icon(24, 2.0, &DIFF).prop("size", 14)];
        if !tight {
            face.push(text(plural(turn.files.len(), "file")).prop("size", "small").prop("weight", "medium"));
        }
        face.push(edits_view::counts(turn.added, turn.removed));
        buttons.push(pane_button(c, Pane::Changes, "pane-changes", "Changes", &format!("Review the changes: {words}"), face));
    }
    let todos = &c.session.todos;
    if !todos.is_empty() {
        let done = todos.iter().filter(|todo| todo.progress == Progress::Done).count();
        let said = if tight { format!("{done}/{}", todos.len()) } else { format!("{done} of {}", todos.len()) };
        let face = vec![icon(24, 2.0, &TASKS).prop("size", 14), text(said).prop("size", "small").prop("weight", "medium")];
        buttons.push(pane_button(c, Pane::Tasks, "pane-tasks", "Tasks", &format!("The checklist: {done} of {} done", todos.len()), face));
    }
    let listed = helpers(c);
    if !listed.is_empty() {
        let said = if tight { listed.len().to_string() } else { plural(listed.len(), "helper") };
        let face = vec![Node::new("Dot").prop("tone", "success"), text(said).prop("size", "small").prop("weight", "medium")];
        buttons.push(pane_button(c, Pane::Helpers, "pane-helpers", "Helpers", &format!("{} Claude started", plural(listed.len(), "helper")), face));
    }
    (!buttons.is_empty()).then(|| row().prop("gap", "xs").prop("align", "center").children(buttons).key("pane-strip"))
}

fn pane_button(c: &Chat, pane: Pane, key: &str, label: &str, title: &str, face: Vec<Node>) -> Node {
    let lit = c.pane == Some(pane);
    let title = format!("{} the {} pane. {title}", if lit { "Close" } else { "Open" }, label.to_lowercase());
    button("", if lit { "secondary" } else { "ghost" }, false, move || toggle(pane))
        .prop("size", "sm")
        .prop("label", label)
        .prop("title", title)
        .child(row().prop("gap", "s").prop("align", "center").children(face))
        .key(key)
}

/// The pane, as the dock draws it: its header, what it holds and, for Changes, its footer. None when no pane is open.
pub fn panel(c: &Chat) -> Option<Node> {
    let pane = open(c)?;
    let (title, subtitle, body, footer) = match pane {
        Pane::Changes => changes_body(c),
        Pane::Tasks => tasks_body(c),
        Pane::Helpers => helpers_body(c),
        Pane::Session => session_body(c),
    };
    let widen_button = (!replaces_chat(c)).then(|| {
        let wide = widened(c);
        icon_button(if wide { "Make the pane narrower" } else { "Make the pane wider" }, if wide { &icons::MINIMIZE_2 } else { &MAXIMIZE }, widen)
            .tooltip(if wide { "Narrower" } else { "Wider, for a long diff" })
            .key("pane-widen")
    });
    // The diff viewer takes comments to send Claude, which the pane doesn't.
    let viewer = (pane == Pane::Changes).then(|| icon_button("Open in the diff viewer", &icons::EXTERNAL_LINK, chat::review_changes).tooltip("Open in the diff viewer, where you can comment").key("pane-viewer"));
    let head = Node::new("Bar")
        .prop("edge", "bottom")
        .key("pane-head")
        .child(
            row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(text(title).prop("weight", "strong"))
                .child(muted(subtitle).prop("size", "small").prop("truncate", true).prop("grow", true))
                .maybe(viewer)
                .maybe(widen_button)
                .child(icon_button("Close", &icons::CLOSE, close).tooltip("Close").key("pane-close")),
        );
    let body = Node::new("Scroll").key("pane-body").child(Node::new("Bar").prop("edge", "none").child(stack().prop("gap", "m").children(body)));
    Some(stack().prop("fill", true).prop("gap", "none").key("pane").child(head).child(body).maybe(footer))
}

/// What each pane holds: its title, its muted subtitle, its body and its footer.
type Parts = (&'static str, String, Vec<Node>, Option<Node>);

fn changes_body(c: &Chat) -> Parts {
    let subtitle = "from Claude's last reply".to_owned();
    let Some((turn, _)) = chat::changes(c) else {
        return ("Changes", subtitle, Vec::new(), None);
    };
    let at = c.pane_file.min(turn.files.len().saturating_sub(1));
    let counts_label = |file: &crate::edits::Changed| {
        let name = relative(&c.cwd, &file.path).rsplit('/').next().unwrap_or_default();
        if file.deleted { format!("{name} deleted −{}", file.removed) } else { format!("{name} +{} −{}", file.added, file.removed) }
    };
    let options: Vec<(String, String)> = turn.files.iter().enumerate().map(|(n, file)| (n.to_string(), counts_label(file))).collect();
    let picked = at.to_string();
    // A few files are a segmented track; more are a menu, as the track would run past the pane.
    let chooser = if turn.files.len() <= TABS_UP_TO {
        let pairs: Vec<(&str, &str)> = options.iter().map(|(value, label)| (value.as_str(), label.as_str())).collect();
        chips("Changed file", &pairs, &picked, |value| chat::with(|c| c.pane_file = value.parse().unwrap_or(0))).segmented()
    } else {
        select("Changed file", &options, &picked, |value| chat::with(|c| c.pane_file = value.parse().unwrap_or(0)))
    };
    let file = &turn.files[at];
    let shown = relative(&c.cwd, &file.path);
    let hunks = c.session.edits.file_patch(&file.path, &c.cwd).map(|patch| diff_preview::parse_patch(&patch)).unwrap_or_default();
    let diff = if hunks.is_empty() {
        muted("Claude's later edits put this file back as it was, so nothing is left to show.").prop("size", "small")
    } else {
        diff_view::full(&format!("pane-diff-{}", file.path), code_view::language_of_path(&file.path), &hunks, Look { split: false, toggle: false })
    };
    let body = vec![
        chooser.key("pane-files"),
        text(shown).prop("mono", true).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("title", file.path.as_str()).key("pane-path"),
        diff.key("pane-diff"),
    ];
    // Undo all puts back every file the session changed, with the dialog Undo on the changes card asks first with.
    let first = c.session.edits.first_at().and_then(|first| c.session.prompts.iter().rev().find(|prompt| prompt.at < first));
    let undone = first.is_some_and(|prompt| c.session.edits.is_undone(&prompt.uuid));
    let undo = match (first, undone) {
        (_, true) => Some(muted("Undone").prop("size", "small").key("pane-undone")),
        (Some(prompt), false) => {
            let (uuid, from) = (prompt.uuid.clone(), prompt.at);
            let waits = crate::fork_view::busy(c).is_some();
            Some(button("Undo all", "ghost", false, move || chat::with(|c| c.session.edits.ask_undo_all(&uuid, from))).prop("size", "sm").prop("disabled", waits).child(icon(24, 2.0, &UNDO).prop("size", 14)).key("pane-undo"))
        }
        (None, false) => None,
    };
    let footer = Node::new("Bar").prop("edge", "top").key("pane-foot").child(
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(row().prop("gap", "s").prop("align", "baseline").prop("grow", true).child(muted(format!("{} ·", plural(turn.files.len(), "file"))).prop("size", "small")).child(edits_view::counts(turn.added, turn.removed)))
            .maybe(undo)
            // Nothing in the chat marks changes as reviewed, so Keep only puts the pane away.
            .child(button("Keep", "outline", false, close).prop("size", "sm").key("pane-keep")),
    );
    ("Changes", subtitle, body, Some(footer))
}

fn tasks_body(c: &Chat) -> Parts {
    let todos = &c.session.todos;
    let done = todos.iter().filter(|todo| todo.progress == Progress::Done).count();
    let working = c.session.working;
    // What is left comes first in a long list, as the checklist above the message box did; the header counts what is done.
    let shown: Vec<_> = if todos.len() > TODOS_LISTED { todos.iter().filter(|todo| todo.progress != Progress::Done).collect() } else { todos.iter().collect() };
    let rows: Vec<Node> = shown.iter().take(TODOS_LISTED).map(|todo| view::todo_line(todo, working)).collect();
    let more = (shown.len() > TODOS_LISTED).then(|| muted(format!("{} more", plural(shown.len() - TODOS_LISTED, "item"))).prop("size", "small"));
    let list = card().prop("variant", "raised").child(stack().prop("gap", "s").children(rows).maybe(more)).key("pane-todos");
    ("Tasks", format!("{done} of {} done", todos.len()), vec![list], None)
}

fn helpers_body(c: &Chat) -> Parts {
    let listed = helpers(c);
    let running = listed.iter().filter(|tool| view::subagent_runs(tool, c)).count();
    let done = listed.len() - running;
    let subtitle = if running > 0 { format!("{running} running") } else { format!("{done} done") };
    let hidden = listed.len().saturating_sub(HELPERS_LISTED);
    let earlier = (hidden > 0).then(|| muted(format!("{} earlier, not listed", plural(hidden, "helper"))).prop("size", "small").key("earlier"));
    let cards = earlier.into_iter().chain(listed.iter().skip(hidden).map(|tool| helper_card(tool, c)));
    ("Helpers", subtitle, cards.collect(), None)
}

/// A helper: its name and how it stands, what it did, the start of its result and the button that opens its own chat.
fn helper_card(tool: &Tool, c: &Chat) -> Node {
    let running = view::subagent_runs(tool, c);
    let failed = matches!(tool.output, Some((_, true)));
    let mark = match (running, failed) {
        (true, _) => ui::spinner(),
        (false, true) => text("✗").prop("tone", "danger"),
        (false, false) => text("✓").prop("tone", "success"),
    };
    let name = if tool.summary.is_empty() { "Helper" } else { tool.summary.as_str() };
    let seen = c.session.meter.agents.get(&tool.id);
    let kind = seen.and_then(|seen| seen.kind.as_deref()).or_else(|| tool.input.fields.iter().find(|(field, _)| field == "subagent_type").map(|(_, kind)| kind.as_str()));
    let calls = seen.filter(|seen| seen.tool_uses > 0).map(|seen| plural(seen.tool_uses as usize, "tool call"));
    let facts = [kind.map(str::to_owned), calls].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let result = tool.output.as_ref().map(|(said, _)| said.trim()).filter(|said| !said.is_empty() && !running);
    let id = tool.id.clone();
    let open = crate::subagent_relay::can_open(c, &tool.id).then(|| button("Open its chat", "outline", false, move || crate::tasks_view::open_subagent(&id)).prop("size", "sm").key("open"));
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(view::lead(mark))
        .child(text(name).prop("weight", "medium").prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", name))
        .maybe((running).then(|| badge("Working", Some("info"))));
    card()
        .key(tool.id.as_str())
        .child(
            stack()
                .prop("gap", "s")
                .child(head)
                .maybe((!facts.is_empty()).then(|| muted(facts).prop("size", "small")))
                .maybe(result.map(|said| text(truncate(said, RESULT_CHARS)).prop("size", "small").prop("clamp", true)))
                .maybe(open),
        )
}

fn session_body(c: &Chat) -> Parts {
    let place = match (c.folder.is_empty(), &c.branch) {
        (true, _) => String::new(),
        (false, Some(branch)) => format!("{} · {branch}", c.folder),
        (false, None) => c.folder.clone(),
    };
    ("Session", place, view::session_sections(c), None)
}

//! The pane docked beside the conversation: Changes, Tasks, Helpers, and the Session sections that used to sit in the side
//! panel's card. One is open at a time. The header's strip of buttons (`strip`) opens and shuts them, so the conversation and
//! the message box are never under one: where the page has no room for both the pane takes the page's place, and its close
//! button brings the conversation back (`view::chat_page`).
//!
//! The strip is one function on its own, so it can sit in the header or over the message box.

use wings_plugin::{
    format::plural,
    session_provider::TaskStatus,
    ui::{Node, button, card, icon, icon_button, icons, muted, row, stack, tab_view, text},
};

use crate::{
    chat::{self, Chat},
    code_view, diff_preview,
    diff_view::{self, Look},
    edits::relative,
    edits_view,
    session::Tool,
    view,
};

/// `hunks` cut to their first `left` lines, and how many lines were left out.
fn cap_lines(hunks: Vec<Vec<diff_preview::Line>>, mut left: usize) -> (Vec<Vec<diff_preview::Line>>, usize) {
    let total: usize = hunks.iter().map(Vec::len).sum();
    let mut kept = Vec::new();
    for mut hunk in hunks {
        if left == 0 {
            break;
        }
        hunk.truncate(left);
        left -= hunk.len();
        kept.push(hunk);
    }
    let drawn: usize = kept.iter().map(Vec::len).sum();
    (kept, total - drawn)
}

/// What the docked pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// A stack of cards, one per thing that is going on (a blocked call, the checklist, the helpers, the changes), each opening
    /// its own pane (`live_stack.rs`).
    Live,
    /// What Claude changed and hasn't committed: every file's diff stacked, each folding under its header.
    Changes,
    /// Claude's checklist.
    Tasks,
    /// The subagents Claude started, a row each: those that run first, then the newest.
    Helpers,
    /// The calls auto mode blocked lately, each with the button that allows it and retries.
    Blocked,
    /// The rest of what the side panel's card held: pull requests, background tasks, folders, mentions, the panes plugins
    /// opened.
    Session,
    /// A tab opened for this chat, by its id, drawn live in the pane (`browsing.rs`): Claude's browser, or a page opened from the
    /// sidebar.
    Tab(u32),
    /// A terminal tab of the project lent to this chat, by its tab's id, drawn live in the pane (`dock.rs`): one you picked or
    /// one Claude opened.
    Terminal(u32),
    /// What /code-review reported, the call `Chat::findings_call` names, listed by file (`findings_view.rs`).
    Review,
}

/// How wide the pane is by default, and widened (a stage for a big diff).
pub const NARROW: u32 = 400;
pub const WIDE: u32 = 640;
/// How wide a browser tab and the Changes pane start: more than any page, so the split gives them all but the
/// conversation's `CHAT_LEAST`, and the room the sidebar leaves when it hides. Pages and diffs read far better wide.
pub const FULL: u32 = 4000;
/// The least the conversation keeps beside the pane. The page has no room for both under `CHAT_LEAST` plus the pane.
pub const CHAT_LEAST: u32 = 360;
/// The widest and narrowest the pane's dragged edge can set it.
pub const MAX: u32 = 1000;
pub const MIN: u32 = 280;
/// The Changes pane stacks every changed file's diff. Up to this many files all start open; past it only the first few do
/// (and the one the pane was opened on), and the rest start folded under their header.
const FILES_OPEN_ALL: usize = 4;
const FILES_OPEN_FIRST: usize = 2;
/// The most diff lines the pane draws over all its files, so a huge change stays inside the page's node budget; the rest is
/// in the diff viewer.
const LINES_DRAWN: usize = 600;
/// The most checklist lines the Tasks pane draws, and helpers the Helpers pane lists.
const TODOS_LISTED: usize = 60;
const HELPERS_LISTED: usize = 40;

/// A page with a plus (the board's changes icon), `list-checks`' check in a circle, `maximize-2` and `undo-2`.
pub(crate) const DIFF: [&str; 4] = ["M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z", "M14 2v4a2 2 0 0 0 2 2h4", "M9 14h6", "M12 11v6"];
/// A shield with a mark in it, on the Blocked button.
pub(crate) const SHIELD: [&str; 3] = ["M12 3l7 3v5c0 4.5-3 8-7 10c-4-2-7-5.5-7-10V6z", "M12 8v4", "M12 16h.01"];
pub(crate) const TASKS: [&str; 2] = ["M21.801 10A10 10 0 1 1 17 3.335", "m9 11 3 3L22 4"];
/// Lucide's `activity`, on the Live button.
pub(crate) const ACTIVITY: [&str; 1] = ["M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"];
/// Lucide's `columns-2`, on the Side by side switch.
const COLUMNS: [&str; 2] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z", "M12 3v18"];
const MAXIMIZE: [&str; 4] = ["M15 3h6v6", "m21 3-7 7", "m3 21 7-7", "M9 21H3v-6"];
pub(crate) const UNDO: [&str; 2] = ["M9 14 4 9l5-5", "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11"];

/// The pane that is open and has something to show: one whose content went (an undone chat, a cleared list) isn't drawn.
pub fn open(c: &Chat) -> Option<Pane> {
    c.pane.filter(|pane| has(c, *pane))
}

/// Whether `pane` has anything to show.
pub fn has(c: &Chat, pane: Pane) -> bool {
    match pane {
        Pane::Live => crate::live_stack::count(c) > 0,
        Pane::Changes => chat::changes(c).is_some(),
        Pane::Tasks => !c.session.conversation.tasks.is_empty(),
        Pane::Helpers => !helpers(c).is_empty(),
        Pane::Blocked => crate::blocked::any(c),
        Pane::Session => !view::session_sections(c).is_empty(),
        Pane::Tab(id) => c.opened.iter().any(|tab| tab.id == id),
        Pane::Terminal(tab) => c.lent.iter().any(|lent| lent.tab == tab),
        Pane::Review => crate::findings_view::reviewed(c).is_some(),
    }
}

/// The subagents this session started, oldest first.
pub fn helpers(c: &Chat) -> Vec<&Tool> {
    c.session.helper_calls().collect()
}

/// How wide the pane is.
pub fn width_of(c: &Chat) -> u32 {
    match open(c) {
        Some(Pane::Tab(_) | Pane::Terminal(_)) => c.tab_width.unwrap_or(FULL),
        Some(Pane::Changes) => c.changes_width.unwrap_or(FULL),
        _ => c.pane_width.unwrap_or(NARROW),
    }
    .clamp(MIN, widest(c))
}

/// The widest the open pane can be set: a browser tab and Changes have no cap but the page's.
fn widest(c: &Chat) -> u32 {
    if gives_way(c) { FULL } else { MAX }
}

/// Where the pane's width is kept: a browser tab and Changes keep their own.
fn width_slot(c: &mut Chat) -> &mut Option<u32> {
    match open(c) {
        Some(Pane::Tab(_) | Pane::Terminal(_)) => &mut c.tab_width,
        Some(Pane::Changes) => &mut c.changes_width,
        _ => &mut c.pane_width,
    }
}

/// Whether the open pane gives way to leave the conversation its least instead of taking the page's place: a browser tab,
/// a lent terminal and Changes, which start wider than most pages have room for.
pub fn gives_way(c: &Chat) -> bool {
    matches!(open(c), Some(Pane::Tab(_) | Pane::Terminal(_) | Pane::Changes))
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
        refresh_changes();
    }
    chat::with(|c| {
        let shut = c.pane == Some(pane);
        left(c, pane, shut);
        c.pane = if shut { None } else { Some(pane) };
        c.usage_open = false;
    });
}

/// What opening Changes asks first: which of the files Claude changed are still on disk, and which git shows uncommitted.
fn refresh_changes() {
    chat::check_edited_files();
    let (run, cwd) = chat::with(|c| (c.run, c.cwd.clone()));
    chat::load_git(run, cwd);
}

/// A hand opened or shut a pane: Live no longer goes by itself, and one shut while things run stays shut until they stop.
fn left(c: &mut Chat, pane: Pane, shut: bool) {
    c.live_came = false;
    if pane == Pane::Live && shut {
        c.live_shut = crate::live_stack::running(c);
    }
}

/// Opens `pane`, also when another one is open: a Live card's header.
pub fn show(pane: Pane) {
    if pane == Pane::Changes {
        refresh_changes();
    }
    chat::with(|c| {
        c.live_came = false;
        c.pane = Some(pane);
        c.usage_open = false;
    });
}

/// The "‹ Live" button: back to the stack from a full view.
pub fn back() {
    show(Pane::Live);
}

/// The pane's close button.
pub fn close() {
    chat::with(|c| {
        if let Some(pane) = c.pane {
            left(c, pane, true);
        }
        c.pane = None;
    });
}

/// The widen button: 400 and 640 points, or a browser tab's and Changes' whole page.
pub fn widen() {
    chat::with(|c| {
        let wide = if gives_way(c) { FULL } else { WIDE };
        let to = if widened(c) { NARROW } else { wide };
        *width_slot(c) = Some(to);
    });
}

/// The pane's dragged edge was let go at `size`.
pub fn resized(size: u32) {
    chat::with(|c| {
        let widest = widest(c);
        *width_slot(c) = Some(size.clamp(MIN, widest));
    });
}

/// The split round the pane says whether the page is too narrow for it beside the conversation.
pub fn set_narrow(narrow: bool) {
    chat::with(|c| {
        // Work that came while the page had no room (or hadn't said yet) didn't bring Live in: it comes once there is room.
        let roomless = c.pane_narrow != Some(false);
        let unmeasured = c.pane_narrow.is_none();
        c.pane_narrow = Some(narrow);
        if roomless && !narrow && c.pane.is_none() && !c.live_shut && crate::live_stack::busy(c) > 0 {
            c.pane = Some(Pane::Live);
            c.live_came = true;
        }
        // So does the newest terminal Claude opened before the page first measured (`dock::heard`), over a Live that came.
        let terminal = c.lent.iter().rev().find(|lent| lent.agent).map(|lent| lent.tab);
        if unmeasured
            && !narrow
            && c.full.is_none()
            && c.pane.is_none_or(|pane| pane == Pane::Live && c.live_came)
            && let Some(tab) = terminal
        {
            c.pane = Some(Pane::Terminal(tab));
            c.dock_front = Some(tab);
            c.live_came = false;
        }
        // And a review that came before it: it waited for the room (`findings_view::arrive`).
        if unmeasured
            && !narrow
            && c.full.is_none()
            && c.pane.is_none_or(|pane| pane == Pane::Live && c.live_came)
            && let Some(wait) = c.findings_wait.take()
        {
            c.findings_call = Some(wait);
            c.pane = Some(Pane::Review);
            c.live_came = false;
        }
    });
}

/// Opens the Changes pane, on `file` (as it is under the folder) when it is one of the changed files, which then starts open
/// even among many folded ones: the changes card's Review button and its file rows.
pub fn open_changes(file: Option<&str>) {
    refresh_changes();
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
    // Everything Claude is doing, in one stack: first in the row, with a working dot while anything runs.
    if crate::live_stack::count(c) > 0 {
        let mut face = vec![icon(24, 2.0, &ACTIVITY).prop("size", 14)];
        if !tight {
            face.push(text("Live").prop("size", "small").prop("weight", "medium"));
        }
        if crate::live_stack::running(c) {
            face.push(Node::new("Dot").prop("state", "working"));
        }
        buttons.push(pane_button(c, Pane::Live, "pane-live", "Live", &format!("What {} is doing now", crate::link::agent_name(c.provider.as_deref())), face));
    }
    if let Some((turn, _)) = chat::changes(c) {
        let words = format!("{}, +{} −{}", plural(turn.files.len(), "file"), turn.added, turn.removed);
        let mut face = vec![icon(24, 2.0, &DIFF).prop("size", 14)];
        if !tight {
            face.push(text(plural(turn.files.len(), "file")).prop("size", "small").prop("weight", "medium"));
        }
        face.push(edits_view::counts(turn.added, turn.removed));
        buttons.push(pane_button(c, Pane::Changes, "pane-changes", "Changes", &format!("Review the changes: {words}"), face));
    }
    let todos = &c.session.conversation.tasks;
    if !todos.is_empty() {
        let done = todos.iter().filter(|todo| todo.status == TaskStatus::Done).count();
        let said = if tight { format!("{done}/{}", todos.len()) } else { format!("{done} of {}", todos.len()) };
        let all_done = done == todos.len();
        let check = icon(24, 2.0, &TASKS).prop("size", 14);
        let face = vec![if all_done { check.prop("tone", "success") } else { check }, text(said).prop("size", "small").prop("weight", "medium")];
        buttons.push(pane_button(c, Pane::Tasks, "pane-tasks", "Tasks", &format!("The checklist: {done} of {} done", todos.len()), face));
    }
    let listed = helpers(c);
    if !listed.is_empty() {
        // While any runs it says how many, with a working dot; once all are done, how many there were.
        let running = listed.iter().filter(|tool| view::subagent_runs(tool, c)).count();
        let said = match (running, tight) {
            (0, true) => listed.len().to_string(),
            (0, false) => plural(listed.len(), "helper"),
            (running, true) => running.to_string(),
            (running, false) => format!("{running} running"),
        };
        let dot = if running > 0 { Node::new("Dot").prop("state", "working") } else { Node::new("Dot").prop("tone", "success") };
        let face = vec![dot, text(said).prop("size", "small").prop("weight", "medium")];
        let title = match running {
            0 => format!("{} Claude started", plural(listed.len(), "helper")),
            running => format!("{} Claude started, {running} running", plural(listed.len(), "helper")),
        };
        // It folds and unfolds the strip over the message box, not a pane.
        let lit = crate::helpers_strip::is_open();
        let title = format!("{} the helpers above the message box. {title}", if lit { "Hide" } else { "Show" });
        buttons.push(
            button("", if lit { "secondary" } else { "ghost" }, false, crate::helpers_strip::toggle)
                .prop("size", "sm")
                .prop("label", "Helpers")
                .prop("title", title)
                .child(row().prop("gap", "s").prop("align", "center").children(face))
                .key("pane-helpers"),
        );
    }
    // What auto mode blocked, while any waits for you: it was only in the Session pane, behind the More menu.
    let blocked = crate::blocked::waiting(c);
    if blocked > 0 {
        let said = if tight { blocked.to_string() } else { format!("{blocked} blocked") };
        let face = vec![icon(24, 2.0, &SHIELD).prop("size", 14).prop("tone", "warn"), text(said).prop("size", "small").prop("weight", "medium")];
        let title = format!("Auto mode blocked {}: allow and retry, or dismiss", plural(blocked, "call"));
        buttons.push(pane_button(c, Pane::Blocked, "pane-blocked", "Blocked", &title, face));
    }
    buttons.extend(crate::dock::header_button(c, tight));
    // Claude's browser: a dot works while Claude does. One tab is a button, which goes to it once it is in a tab of its own
    // (an external-link mark says so); more are a menu listing each with where it is.
    let browsers: Vec<&crate::browsing::Opened> = crate::browsing::tabs(c).collect();
    if let [first, ..] = browsers[..] {
        let mut face = vec![icon(24, 2.0, &crate::browsing::GLOBE).prop("size", 14)];
        if !tight {
            face.push(text("Browser").prop("size", "small").prop("weight", "medium"));
        }
        if browsers.len() > 1 {
            face.push(text(browsers.len().to_string()).prop("size", "small").prop("tone", "muted"));
            face.push(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12).prop("tone", "muted"));
        } else if first.own {
            face.push(icon(24, 2.0, &icons::EXTERNAL_LINK).prop("size", 12).prop("tone", "muted"));
        }
        if c.session.working {
            face.push(Node::new("Dot").prop("state", "working"));
        }
        let lit = browsers.iter().any(|tab| c.pane == Some(Pane::Tab(tab.id)));
        let face = row().prop("gap", "s").prop("align", "center").children(face);
        let button = if browsers.len() > 1 {
            let trigger = button("", if lit { "secondary" } else { "ghost" }, false, || {}).prop("size", "sm").prop("label", "Browser").prop("title", format!("Claude's {} browser tabs", browsers.len())).child(face);
            let items = browsers.iter().map(|tab| {
                let (id, own) = (tab.id, tab.own);
                let title = if tab.title.is_empty() { "Claude's tab" } else { tab.title.as_str() };
                let words = format!("{title} · {}", crate::browsing::place_of(tab));
                button(words.as_str(), "ghost", false, move || if own { crate::browsing::go_to_tab(id) } else { show(Pane::Tab(id)) }).prop("label", words)
            });
            wings_plugin::ui::menu(trigger, items, true)
        } else if first.own {
            let id = first.id;
            button("", if lit { "secondary" } else { "ghost" }, false, move || crate::browsing::go_to_tab(id)).prop("size", "sm").prop("label", "Browser").prop("title", "Go to Claude's browser, in a tab of its own").child(face)
        } else {
            let pane = Pane::Tab(first.id);
            let title = format!("{} the browser pane. Claude's browser, live beside the chat", if lit { "Close" } else { "Open" });
            button("", if lit { "secondary" } else { "ghost" }, false, move || toggle(pane)).prop("size", "sm").prop("label", "Browser").prop("title", title).child(face)
        };
        buttons.push(button.key("pane-browser"));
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

/// The pane, as the dock draws it: its header, with Changes' counts and switches, and what it holds. None when no pane is open.
pub fn panel(c: &Chat) -> Option<Node> {
    let pane = open(c)?;
    let (title, subtitle, body, tools) = match pane {
        Pane::Live => ("Live".to_owned(), crate::live_stack::subtitle(c), crate::live_stack::body(c), None),
        Pane::Changes => changes_body(c),
        Pane::Tasks => tasks_body(c),
        Pane::Helpers => helpers_body(c),
        Pane::Blocked => ("Blocked".to_owned(), "by auto mode".to_owned(), vec![stack().prop("gap", "s").children(crate::blocked::rows(c)).key("pane-blocked")], None),
        Pane::Session => session_body(c),
        Pane::Tab(id) => tab_body(c, id),
        Pane::Terminal(tab) => crate::dock::body(c, tab),
        Pane::Review => crate::findings_view::pane_body(c),
    };
    // Claude's browser and a lent terminal take all the room under the head, which the stacks round it pass on.
    let fills = matches!(pane, Pane::Tab(_) | Pane::Terminal(_));
    let widen_button = (!replaces_chat(c)).then(|| {
        let wide = widened(c);
        icon_button(if wide { "Make the pane narrower" } else { "Make the pane wider" }, if wide { &icons::MINIMIZE_2 } else { &MAXIMIZE }, widen)
            .tooltip(if wide { "Narrower" } else { "Wider, for a long diff" })
            .key("pane-widen")
    });
    // The board's header: the title at the left, then the muted subtitle beside the actions at the right. The diff viewer,
    // which takes comments to send Claude, is a button on the Changes pane's path row.
    // The stack's title has a dot that works while Claude does; every other pane goes back to the stack from its head, where the
    // page has room for the pane beside the chat.
    let lead = if pane == Pane::Live {
        let dot = if c.session.working { Node::new("Dot").prop("state", "working") } else { Node::new("Dot").prop("tone", "info") };
        Some(dot)
    } else {
        (c.pane_narrow != Some(true) && has(c, Pane::Live)).then(|| {
            let face = row().prop("gap", "xs").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text("Live").prop("size", "small"));
            button("", "ghost", false, back).prop("size", "sm").prop("label", "Back to live").prop("title", "Back to everything that is going on").child(face).key("pane-back")
        })
    };
    // Claude's browser has a button too many to leave the subtitle a place in the row: it sits under the title. Where the
    // dock holds more than one thing, a tab for each takes the title's place.
    let heading = if let Some(tabs) = crate::dock::tabs(c) {
        vec![tabs]
    } else if fills {
        vec![stack().prop("gap", "none").prop("grow", true).child(text(title.clone()).prop("weight", "strong").prop("truncate", true).prop("title", title)).child(muted(subtitle).prop("size", "small").prop("truncate", true))]
    } else {
        vec![text(title.clone()).prop("weight", "strong").prop("grow", true).prop("truncate", true).prop("title", title), muted(subtitle).prop("size", "small").prop("truncate", true)]
    };
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .key("pane-head")
        .maybe(lead)
        .children(heading)
        .maybe(tools)
        .maybe(widen_button)
        .children(crate::dock::head_buttons(c, pane))
        // A dock item's one close button closes it for good; the header's buttons hide the dock.
        .child(if crate::dock::items(c).contains(&pane) { crate::dock::close_button(c, pane, "pane-close") } else { icon_button("Close", &icons::CLOSE, close).tooltip("Close").key("pane-close") });
    let body = stack().prop("gap", "m").prop("fill", fills).key("pane-body").children(body);
    // The Live stack's cards fade and rise in as tools start, instead of appearing at once, fade out as they finish, and the
    // cards after one glide to its new height instead of jumping (`exit` needs Wings 0.2.185; an older one ignores it).
    let body = if pane == Pane::Live { body.prop("enter", "rise").prop("exit", "fade") } else { body };
    // An inset card, raised off the page, as the board draws it, in the column the dock leaves. The bar fills the column, so a card
    // taller than the window shrinks to it and scrolls: a bar that doesn't never shrinks, and the Changes pane ran past the foot.
    // Claude's browser fills all the room under its head, so its card fills the bar instead of shrinking to what it holds (Wings
    // 0.2.184 or later).
    let inside = stack().prop("gap", "m").prop("fill", fills).child(head).child(body);
    let card = if fills { card().prop("variant", "raised").prop("fill", true) } else { card().prop("variant", "raised").prop("scroll", true) }.child(inside);
    Some(Node::new("Bar").prop("edge", "none").prop("fill", true).key("pane").child(card))
}

/// What each pane holds: its title, its muted subtitle, its body and what more its head has.
type Parts = (String, String, Vec<Node>, Option<Node>);

fn changes_body(c: &Chat) -> Parts {
    let Some((turn, _)) = chat::changes(c) else {
        return ("Changes".to_owned(), String::new(), Vec::new(), None);
    };
    // Every file's diff is stacked, so you scroll through them all. Each file folds under its header: a few files start open,
    // many start folded but for the first ones and the file the pane was opened on (`open_changes`).
    let focus = c.pane_file.min(turn.files.len().saturating_sub(1));
    let start_open = |n: usize| turn.files.len() <= FILES_OPEN_ALL || n < FILES_OPEN_FIRST || n == focus;
    let mut left = LINES_DRAWN;
    let mut body: Vec<Node> = Vec::new();
    for (n, file) in turn.files.iter().enumerate() {
        let key = format!("pane-file-{}", file.path);
        // The fold's state is kept as a flip from how the file starts, so it needs no list of files.
        let open = start_open(n) != code_view::is_open(&key);
        let shown = relative(&c.cwd, &file.path);
        let (folder, name) = shown.rsplit_once('/').map_or(("", shown), |(folder, name)| (folder, name));
        let mut face = row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(icon(24, 2.0, if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 14).prop("tone", "muted"))
            .child(text(name).prop("mono", true).prop("size", "small").prop("weight", "medium").prop("truncate", true));
        if !folder.is_empty() {
            face = face.child(text(folder).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("grow", true));
        }
        if file.deleted {
            face = face.child(muted("deleted").prop("size", "small"));
        }
        face = face.child(edits_view::counts(file.added, file.removed));
        let toggle_key = key.clone();
        let head = row()
            .prop("gap", "xs")
            .prop("align", "center")
            .child(
                button("", "ghost", false, move || code_view::toggle(&toggle_key))
                    .prop("size", "sm")
                    .prop("grow", true)
                    .prop("label", format!("{} {shown}", if open { "Fold" } else { "Unfold" }))
                    .prop("title", file.path.as_str())
                    .child(face),
            )
            // The diff viewer takes comments to send Claude, which the pane doesn't.
            .child(icon_button("Open in the diff viewer", &icons::EXTERNAL_LINK, chat::review_changes).tooltip("Open in the diff viewer, where you can comment").key(format!("pane-viewer-{}", file.path)))
            .key(format!("pane-head-{}", file.path));
        let mut section = stack().prop("gap", "xs").key(format!("pane-file-{}", file.path)).child(head);
        if open {
            let hunks = chat::file_patch(c, &file.path).map(|patch| diff_preview::parse_patch(&patch)).unwrap_or_default();
            let total: usize = hunks.iter().map(Vec::len).sum();
            if hunks.is_empty() {
                section = section.child(muted("Claude's later edits put this file back as it was, so nothing is left to show.").prop("size", "small"));
            } else if left == 0 {
                section = section.child(muted(format!("{}, open in the diff viewer", plural(total, "line"))).prop("size", "small"));
            } else {
                let (kept, hidden) = cap_lines(hunks, left);
                left -= total - hidden;
                section = section.child(diff_view::full(&format!("pane-diff-{}", file.path), code_view::language_of_path(&file.path), &kept, Look { split: c.diff_split, toggle: false }, c.wrap_code));
                if hidden > 0 {
                    section = section.child(muted(format!("{} more, open in the diff viewer", plural(hidden, "line"))).prop("size", "small"));
                }
            }
        }
        body.push(section);
    }
    // The pane follows the Diff layout and Long lines settings, with one switch each for all its files, as the diff viewer has.
    let split = c.diff_split;
    let layout = button("", if split { "secondary" } else { "ghost" }, false, move || drop(crate::prefs::diff_split().set(!split)))
        .prop("size", "icon-sm")
        .prop("label", "Side by side")
        .prop("title", "Side by side")
        .child(icon(24, 2.0, &COLUMNS).prop("size", 14))
        .key("pane-layout");
    let tools = row().prop("gap", "xs").prop("align", "center").child(edits_view::counts(turn.added, turn.removed)).child(layout).child(crate::status_view::wrap_button("pane", c));
    ("Changes".to_owned(), format!("{} changed", plural(turn.files.len(), "file")), body, Some(tools))
}

fn tasks_body(c: &Chat) -> Parts {
    let todos = &c.session.conversation.tasks;
    let done = todos.iter().filter(|todo| todo.status == TaskStatus::Done).count();
    let working = c.session.working;
    // What is left comes first in a long list, as the checklist above the message box did; the header counts what is done.
    let shown: Vec<_> = if todos.len() > TODOS_LISTED { todos.iter().filter(|todo| todo.status != TaskStatus::Done).collect() } else { todos.iter().collect() };
    let rows: Vec<Node> = shown.iter().take(TODOS_LISTED).map(|todo| view::todo_line(todo, working)).collect();
    let more = (shown.len() > TODOS_LISTED).then(|| muted(format!("{} more", plural(shown.len() - TODOS_LISTED, "item"))).prop("size", "small"));
    // Plain rows: the pane is already the raised card, and a second one inside it drew a second border.
    let list = stack().prop("gap", "s").children(rows).maybe(more).key("pane-todos");
    ("Tasks".to_owned(), format!("{done} of {} done", todos.len()), vec![list], None)
}

/// The helpers in the order the pane lists them: those that run, then those that are done, each newest first.
pub(crate) fn helpers_in_order(c: &Chat) -> Vec<&Tool> {
    let mut listed = helpers(c);
    listed.reverse();
    // Stable, so each group keeps the newest first.
    listed.sort_by_key(|tool| !view::subagent_runs(tool, c));
    listed
}

/// Each helper is a row: how it stands, its name, its kind, model, calls and time, and a click opens its own chat. A row
/// each, so a long session's helpers fit: a card each, with its result and a button, took the whole pane for four.
fn helpers_body(c: &Chat) -> Parts {
    let listed = helpers_in_order(c);
    let running = listed.iter().filter(|tool| view::subagent_runs(tool, c)).count();
    let done = listed.len() - running;
    let subtitle = match (running, done) {
        (0, done) => format!("{done} done"),
        (running, 0) => format!("{running} running"),
        (running, done) => format!("{running} running · {done} done"),
    };
    let hidden = listed.len().saturating_sub(HELPERS_LISTED);
    let earlier = (hidden > 0).then(|| muted(format!("{} earlier, not listed", plural(hidden, "helper"))).prop("size", "small").key("earlier"));
    let rows = listed.iter().take(HELPERS_LISTED).map(|tool| view::subagent_row(tool, c));
    let list = stack().prop("gap", "xs").children(rows).maybe(earlier).key("pane-helpers");
    ("Helpers".to_owned(), subtitle, vec![list], None)
}

/// Claude's browser: the tab, drawn live in all the room the pane leaves.
/// Claude's tab, drawn live; or, while it is in a tab of its own, what points at it there.
fn tab_body(c: &Chat, id: u32) -> Parts {
    if crate::browsing::is_own(c, id) && c.opened.iter().any(|tab| tab.id == id && tab.is_browser()) {
        return ("Browser".to_owned(), "In its own tab".to_owned(), vec![crate::browsing::pointer(c, id)], None);
    }
    let Some(opened) = c.opened.iter().find(|tab| tab.id == id).filter(|tab| !tab.is_browser()) else {
        return ("Browser".to_owned(), "Claude's tab".to_owned(), vec![tab_view(&id.to_string()).prop("fill", true)], None);
    };
    let title = if opened.title.is_empty() { opened.kind.clone() } else { opened.title.clone() };
    (title, opened.kind.clone(), vec![tab_view(&id.to_string()).prop("fill", true)], None)
}

fn session_body(c: &Chat) -> Parts {
    let place = match (c.folder.is_empty(), &c.branch) {
        (true, _) => String::new(),
        (false, Some(branch)) => format!("{} · {branch}", c.folder),
        (false, None) => c.folder.clone(),
    };
    ("Session".to_owned(), place, view::session_sections(c), None)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::session::Session;

    /// `count` files `/shop/src/f0.rs`..., each with `lines` added lines.
    fn with_files(count: usize, lines: usize) {
        chat::with(|c| {
            c.cwd = "/shop".into();
            c.session = Session::default();
            c.pane = Some(Pane::Changes);
            c.pane_file = 0;
            for n in 0..count {
                let patch: Vec<String> = (0..lines).map(|line| format!("+line {line} of file {n}")).collect();
                let result = json!({ "tool_use_result": { "filePath": format!("/shop/src/f{n}.rs"), "structuredPatch": [{ "oldStart": 1, "oldLines": 0, "newStart": 1, "newLines": lines, "lines": patch }] } });
                c.session.edits.heard(&result, 1);
            }
        });
    }

    fn drawn() -> String {
        chat::with(|c| changes_body(c).2.into_iter().map(|node| wings_plugin::ui::tree_json(node).to_string()).collect::<String>())
    }

    #[test]
    fn every_changed_file_is_drawn_at_once_with_its_diff_and_no_chooser() {
        with_files(3, 2);
        let page = drawn();
        for n in 0..3 {
            assert!(page.contains(&format!("f{n}.rs")) && page.contains(&format!("line 1 of file {n}")), "file {n} is drawn: {page}");
        }
        assert!(!page.contains("Changed file"), "no chooser: {page}");
    }

    #[test]
    fn folding_a_file_hides_its_diff_and_unfolding_brings_it_back() {
        with_files(2, 2);
        let key = "pane-file-/shop/src/f1.rs";
        code_view::toggle(key);
        let page = drawn();
        assert!(page.contains("line 1 of file 0") && !page.contains("line 1 of file 1"), "{page}");
        assert!(page.contains("f1.rs"), "the header stays: {page}");
        code_view::toggle(key);
        assert!(drawn().contains("line 1 of file 1"));
    }

    #[test]
    fn many_files_start_folded_but_the_first_and_the_one_the_pane_opened_on() {
        with_files(7, 2);
        chat::with(|c| c.pane_file = 5);
        let page = drawn();
        for (n, open) in [(0, true), (1, true), (2, false), (4, false), (5, true), (6, false)] {
            assert_eq!(page.contains(&format!("line 1 of file {n}")), open, "file {n}");
        }
        assert!(page.contains("f6.rs"), "folded files still have a header");
    }

    #[test]
    fn a_huge_change_draws_no_more_than_the_line_cap_and_points_to_the_diff_viewer() {
        with_files(3, LINES_DRAWN);
        let page = drawn();
        assert!(page.contains("line 0 of file 0") && !page.contains("line 0 of file 1"), "the first file takes the cap");
        assert!(page.contains(&format!("{} lines, open in the diff viewer", LINES_DRAWN)), "{page}");
        with_files(1, LINES_DRAWN + 50);
        let page = drawn();
        assert!(page.contains("50 lines more, open in the diff viewer") && !page.contains(&format!("line {} of file 0", LINES_DRAWN)), "{page}");
    }
}

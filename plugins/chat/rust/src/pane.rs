//! The pane docked beside the conversation: Live, Tasks, and the Session sections that used to sit in the side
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
    edits_view,
    session::Tool,
    view,
};

/// What the docked pane shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// A stack of cards, one per thing that is going on (a blocked call, the checklist, the helpers, the changes), each opening
    /// its own pane (`live_stack.rs`).
    Live,
    /// Claude's checklist.
    Tasks,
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
    /// The threads of a project's coordinator, grouped by what they need, one opened with its report and a field to steer it
    /// (`threads_pane.rs`).
    Threads,
    /// What every thread of the coordinator's project starts from: its instructions, repos, memory and files (`context_pane.rs`).
    Context,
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
/// The most checklist lines the Tasks pane draws.
const TODOS_LISTED: usize = 60;

/// A page with a plus (the board's changes icon), `list-checks`' check in a circle, `maximize-2` and `undo-2`.
pub(crate) const DIFF: [&str; 4] = ["M15 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V7z", "M14 2v4a2 2 0 0 0 2 2h4", "M9 14h6", "M12 11v6"];
/// A shield with a mark in it, on the Blocked button.
pub(crate) const SHIELD: [&str; 3] = ["M12 3l7 3v5c0 4.5-3 8-7 10c-4-2-7-5.5-7-10V6z", "M12 8v4", "M12 16h.01"];
pub(crate) const TASKS: [&str; 2] = ["M21.801 10A10 10 0 1 1 17 3.335", "m9 11 3 3L22 4"];
/// Lucide's `activity`, on the Live button.
pub(crate) const ACTIVITY: [&str; 1] = ["M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"];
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
        Pane::Tasks => !c.session.conversation.tasks.is_empty(),
        Pane::Blocked => crate::blocked::any(c),
        Pane::Session => !view::session_sections(c).is_empty(),
        Pane::Tab(id) => c.opened.iter().any(|tab| tab.id == id),
        Pane::Terminal(tab) => c.lent.iter().any(|lent| lent.tab == tab),
        Pane::Review => crate::findings_view::reviewed(c).is_some(),
        Pane::Threads | Pane::Context => c.home.is_some(),
    }
}

/// The subagents this session started, oldest first.
pub fn helpers(c: &Chat) -> Vec<&Tool> {
    c.session.helper_calls().collect()
}

/// How wide the pane is.
pub fn width_of(c: &Chat) -> u32 {
    match open(c) {
        Some(pane) if is_wide(c, pane) => c.tab_width.unwrap_or(FULL),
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
        Some(pane) if is_wide(c, pane) => &mut c.tab_width,
        _ => &mut c.pane_width,
    }
}

/// Whether the open pane gives way to leave the conversation its least instead of taking the page's place: a browser tab,
/// a lent terminal and Changes, which start wider than most pages have room for.
pub fn gives_way(c: &Chat) -> bool {
    open(c).is_some_and(|pane| is_wide(c, pane))
}

/// Whether `pane` is one of the wide ones: a browser tab, a lent terminal, and a thread's live chat in the Threads pane.
fn is_wide(c: &Chat, pane: Pane) -> bool {
    matches!(pane, Pane::Tab(_) | Pane::Terminal(_)) || (pane == Pane::Threads && crate::threads_pane::live_tab(c).is_some())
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
    chat::with(|c| {
        let shut = c.pane == Some(pane);
        left(c, pane, shut);
        c.pane = if shut { None } else { Some(pane) };
        c.usage_open = false;
    });
    opened(pane);
}

/// What a pane reads when it opens: the Context pane's files.
fn opened(pane: Pane) {
    if pane == Pane::Context && chat::with(|c| c.pane == Some(pane)) {
        crate::context_pane::load();
    }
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
    chat::with(|c| {
        c.live_came = false;
        c.pane = Some(pane);
        c.usage_open = false;
    });
    opened(pane);
}

/// The "‹ Live" button: back to the stack from a full view, or, with nothing live, the pane hides, keeping a terminal or tab
/// beside the chat for the header's button and the tab menu.
pub fn back() {
    if chat::with(|c| has(c, Pane::Live)) {
        show(Pane::Live);
    } else {
        chat::with(|c| c.pane = None);
    }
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
    // The repo's uncommitted changes, in the diff viewer: not a pane, the viewer reads far better than one stacked in the dock.
    if let Some(total) = chat::changes(c) {
        let words = format!("{}, +{} −{}", plural(total.files, "file"), total.added, total.removed);
        let mut face = vec![icon(24, 2.0, &DIFF).prop("size", 14)];
        if !tight {
            face.push(text(plural(total.files, "file")).prop("size", "small").prop("weight", "medium"));
        }
        face.push(edits_view::counts(total.added, total.removed));
        buttons.push(
            button("", "ghost", false, chat::review_changes)
                .prop("size", "sm")
                .prop("label", "Changes")
                .prop("title", format!("Open the uncommitted changes in the diff viewer: {words}"))
                .child(row().prop("gap", "s").prop("align", "center").children(face))
                .key("pane-changes"),
        );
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
        let agent = crate::link::agent_name(c.provider.as_deref());
        let title = match running {
            0 => format!("{} {agent} started", plural(listed.len(), "helper")),
            running => format!("{} {agent} started, {running} running", plural(listed.len(), "helper")),
        };
        // It folds and unfolds the strip over the message box, not a pane.
        crate::helpers_strip::settle(c);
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
    buttons.extend(crate::threads_pane::chip(c, tight));
    buttons.extend(crate::dock::header_button(c, tight));
    // Claude's browser: a dot works while Claude does. One tab is a button, which goes to it once it is in a tab of its own
    // (an external-link mark says so); more are a menu listing each with where it is.
    let browsers: Vec<&crate::browsing::Opened> = crate::browsing::tabs(c).collect();
    let agent = crate::link::agent_name(c.provider.as_deref());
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
            let trigger = button("", if lit { "secondary" } else { "ghost" }, false, || {}).prop("size", "sm").prop("label", "Browser").prop("title", format!("{agent}'s {} browser tabs", browsers.len())).child(face);
            let items = browsers.iter().map(|tab| {
                let (id, own) = (tab.id, tab.own);
                let title = if tab.title.is_empty() { format!("{agent}'s tab") } else { tab.title.clone() };
                let words = format!("{title} · {}", crate::browsing::place_of(tab));
                button(words.as_str(), "ghost", false, move || if own { crate::browsing::go_to_tab(id) } else { show(Pane::Tab(id)) }).prop("label", words)
            });
            wings_plugin::ui::menu(trigger, items, true)
        } else if first.own {
            let id = first.id;
            button("", if lit { "secondary" } else { "ghost" }, false, move || crate::browsing::go_to_tab(id)).prop("size", "sm").prop("label", "Browser").prop("title", format!("Go to {agent}'s browser, in a tab of its own")).child(face)
        } else {
            let pane = Pane::Tab(first.id);
            let title = format!("{} the browser pane. {agent}'s browser, live beside the chat", if lit { "Close" } else { "Open" });
            button("", if lit { "secondary" } else { "ghost" }, false, move || toggle(pane)).prop("size", "sm").prop("label", "Browser").prop("title", title).child(face)
        };
        buttons.push(button.key("pane-browser"));
    }
    (!buttons.is_empty()).then(|| row().prop("gap", "xs").prop("align", "center").children(buttons).key("pane-strip"))
}

pub(crate) fn pane_button(c: &Chat, pane: Pane, key: &str, label: &str, title: &str, face: Vec<Node>) -> Node {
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
        Pane::Tasks => tasks_body(c),
        Pane::Blocked => ("Blocked".to_owned(), "by auto mode".to_owned(), vec![stack().prop("gap", "s").children(crate::blocked::rows(c)).key("pane-blocked")], None),
        Pane::Session => session_body(c),
        Pane::Tab(id) => tab_body(c, id),
        Pane::Terminal(tab) => crate::dock::body(c, tab),
        Pane::Review => crate::findings_view::pane_body(c),
        Pane::Threads => {
            let (subtitle, body) = crate::threads_pane::body(c);
            ("Threads".to_owned(), subtitle, body, None)
        }
        Pane::Context => ("Context".to_owned(), String::new(), crate::context_pane::body(c), None),
    };
    let coordinator_pane = matches!(pane, Pane::Threads | Pane::Context);
    // Claude's browser and a lent terminal take all the room under the head, which the stacks round it pass on.
    let fills = matches!(pane, Pane::Tab(_) | Pane::Terminal(_)) || (pane == Pane::Threads && crate::threads_pane::live_tab(c).is_some());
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
    let lead = if coordinator_pane {
        None
    } else if pane == Pane::Live {
        let dot = if c.session.working { Node::new("Dot").prop("state", "working") } else { Node::new("Dot").prop("tone", "info") };
        Some(dot)
    } else {
        (c.pane_narrow != Some(true) && (has(c, Pane::Live) || crate::dock::items(c).contains(&pane))).then(|| {
            let face = row().prop("gap", "xs").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text("Live").prop("size", "small"));
            button("", "ghost", false, back).prop("size", "sm").prop("label", "Back to live").prop("title", "Back to everything that is going on").child(face).key("pane-back")
        })
    };
    // Claude's browser has a button too many to leave the subtitle a place in the row: it sits under the title. Where the
    // dock holds more than one thing, a tab for each takes the title's place.
    let heading = if coordinator_pane {
        vec![crate::threads_pane::switch(c), stack().prop("grow", true)]
    } else if let Some(tabs) = crate::dock::tabs(c) {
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
        .maybe((!coordinator_pane).then(|| add_menu(c, pane)))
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

/// The pane head's + menu: a new terminal at the chat's folder, which comes in as a tab of the pane, the changes in the diff
/// viewer, and each other pane that has something to show.
fn add_menu(c: &Chat, front: Pane) -> Node {
    let terminal = view::menu_item("New terminal", crate::tab_face::new_terminal).prop("title", "A terminal at the chat's folder, as a tab of this pane");
    let changes = chat::changes(c).map(|_| view::menu_item("Changes", chat::review_changes).prop("title", "The uncommitted changes, in the diff viewer"));
    let panes = [(Pane::Live, "Live"), (Pane::Tasks, "Tasks"), (Pane::Session, "Session"), (Pane::Blocked, "Blocked"), (Pane::Review, "Code review")]
        .into_iter()
        .filter(|(pane, _)| *pane != front && has(c, *pane))
        .map(|(pane, label)| view::menu_item(label, move || show(pane)));
    let trigger = Node::new("Button")
        .prop("variant", "ghost")
        .prop("size", "icon-sm")
        .prop("label", "Add to the pane")
        .prop("title", "Add to the pane: a terminal, the changes or another pane")
        .child(icon(24, 2.0, &icons::PLUS).prop("size", 16));
    let items: Vec<Node> = [terminal].into_iter().chain(changes).chain(panes).collect();
    wings_plugin::ui::menu(trigger, items, true).key("pane-add")
}

/// What each pane holds: its title, its muted subtitle, its body and what more its head has.
type Parts = (String, String, Vec<Node>, Option<Node>);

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

/// Claude's browser: the tab, drawn live in all the room the pane leaves.
/// Claude's tab, drawn live; or, while it is in a tab of its own, what points at it there.
fn tab_body(c: &Chat, id: u32) -> Parts {
    if crate::browsing::is_own(c, id) && c.opened.iter().any(|tab| tab.id == id && tab.is_browser()) {
        return ("Browser".to_owned(), "In its own tab".to_owned(), vec![crate::browsing::pointer(c, id)], None);
    }
    let Some(opened) = c.opened.iter().find(|tab| tab.id == id).filter(|tab| !tab.is_browser()) else {
        return ("Browser".to_owned(), format!("{}'s tab", crate::link::agent_name(c.provider.as_deref())), vec![tab_view(&id.to_string()).prop("fill", true)], None);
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

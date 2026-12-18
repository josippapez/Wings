//! What the chat page shows: the conversation in a reading column, newest at the bottom and kept there while you read
//! the end, and a floating message box with the model, effort and mode pickers in it. Your messages are bubbles on the
//! right; Claude's replies are plain text; its tool calls fold into one line per run of them; a question it asks is a
//! card: Allow, Always allow and Deny with a reason; its questions with options to pick; its plan to approve. A header
//! like a terminal pane's names the session and holds the chat's actions, and Wings' own Past sessions opens over it.

use wings_plugin::{
    format::{clock, grouped, plural, truncate},
    local_time::local,
    markdown::markdown,
    pace,
    session_provider::{self as wire, TaskStatus},
    ui::{
        Entry, Node, badge, button, card, chip, confirm, disclosure, empty, entry, icon, icon_button, icons, list, list_button, loading, muted,
        notice, row, rows_card, select, slot, spinner, stack, text, text_input,
    },
};

use crate::{
    chat::{self, Chat, PAGE, State},
    code_view,
    folds::Kind,
    pictures_view::thumbs,
    prefs,
    session::{Ask, Detail, Diff, Draft, Finished, MODES, Row, Session, Task, Tool, Walk, exit_code, files_found, model_name},
    usage::Panel,
};

/// An arrow up, a square and a cross, in a 14-point box.
pub(crate) const SEND: &str = "M7 12V2M2.5 6.5 7 2l4.5 4.5";
/// An arrow down, in a 14-point box.
const DOWN: &str = "M7 2v10M2.5 7.5 7 12l4.5-4.5";
const STOP: &str = "M3.5 3.5h7v7h-7z";
const CLOSE: &str = "M3.5 3.5l7 7M10.5 3.5l-7 7";

/// The conversation's column, as wide as a page meant for reading.
pub(crate) const COLUMN: u32 = 700;
/// The column of the Wide choice, and the width the Full choice asks for: more than any tab holds, so the column is as wide as
/// the room the panels leave (the app keeps its margins and the panel clear). The prompt rail has no room beside it then.
const WIDE_COLUMN: u32 = 1000;
const FULL_COLUMN: u32 = 4000;

/// The least the conversation's column narrows to beside the pane before it moves left: a line of text and the message box's
/// model, mode and send controls still sit in it comfortably.
const COLUMN_LEAST: u32 = 480;
/// What the page's padding adds on each side of the centred column: a column that narrows to the room starts this far in, so the
/// split is told the width of the column with it, which puts the column's own edge where it sits without the pane.
const GUTTER: u32 = 14;

/// How wide the conversation's column is (`prefs::chat_width`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Width {
    Reading,
    Wide,
    Full,
}

impl Width {
    pub(crate) fn of(stored: &str) -> Self {
        match stored {
            "wide" => Self::Wide,
            "full" => Self::Full,
            _ => Self::Reading,
        }
    }

    /// The column's `maxWidth`.
    pub(crate) fn column(self) -> u32 {
        match self {
            Self::Reading => COLUMN,
            Self::Wide => WIDE_COLUMN,
            Self::Full => FULL_COLUMN,
        }
    }
}

/// The column's width in this chat.
pub(crate) fn column_of(c: &Chat) -> u32 {
    Width::of(&c.chat_width).column()
}

/// The most nodes the conversation sends. The app draws a page of at most 5,000, and a long session's whole history
/// made more: the page was refused and stayed on Loading. The toolbar and the message box take the rest.
pub(crate) const BUDGET: usize = 3_500;

/// The most nodes the whole page may make, under the 5,000 Wings draws: what the conversation leaves to the rest of the page
/// and to what a step adds before the next build.
const PAGE_NODES: usize = 4_800;

/// The least the conversation keeps, whatever the rest of the page takes.
const BUDGET_LEAST: usize = 600;

/// The most subagents the side panel lists, the newest, as it sends a row for each.
const SUBAGENTS_LISTED: usize = 60;

/// How many nodes the conversation may make: `BUDGET`, less what the rest of the page (the header, the message box and the side
/// panel, whose lists grow with the session) and the reply being written take from the page's 5,000.
fn budget(c: &Chat) -> usize {
    let side: usize = if side_shown(c) { side(c).iter().map(Node::count).sum() } else { 0 };
    let outside = header(c).count() + composer(c).count() + side + BUDGET / 4;
    PAGE_NODES.saturating_sub(outside).clamp(BUDGET_LEAST, BUDGET)
}
/// The side panel's width, while it is in the chat. It floats over the right of the tab and takes no width from the
/// conversation, which stays centered in the whole tab. The column is 760 wide, drawn with 8 points of margin either side,
/// so the panel sits beside it while the tab holds that and the panel (with its 12 points of padding) either side of the
/// centre; narrower, it covers the conversation's right side down to the message box, and Escape or a press outside puts
/// it away.
const SIDE: u32 = 340;
/// In a narrower tab, the open panel moves the conversation and the message box left, only as far as keeps the column
/// (with its 8 points of margin either side) clear of the panel: they went under it, cutting off long lines, code and
/// errors. That needs a tab that holds a column of at least 480 points and the panel; with a prompt rail, one that keeps
/// the rail's room beside the whole column once it is moved (the app's 64-point rail and 28-point gap either side, and the
/// app's 8-point steps), so moving never takes the rail away.
/// The widest the collapsed pill gets: the panel's own width. Past it the project and branch are cut.
const RAIL_MOST: u32 = SIDE;
/// How tall the open panel is at most, above the conversation, before its sections scroll inside it.
const INLINE_HEIGHT: u32 = 220;
/// The most subagents the session panel lists.
/// How tall a panel section's list is at most, in points: about eight of a pull request's 34-point rows. Past it the list scrolls inside.
pub(crate) const LIST_HEIGHT: u32 = 280;
pub fn view() -> Vec<Node> {
    let page = chat::with(|c| {
        crate::refs_view::scan(c);
        crate::refs_view::publish(c);
        wings_plugin::ui::palette(crate::mods_view::palette(c));
        crate::search::refresh(c);
        crate::bookmarks::refresh(c);
        // A plan opened as a document takes the tab's place until you go back.
        vec![crate::plan_doc_view::page_of(c).unwrap_or_else(|| chat_page(c))]
    });
    // The tool rows the page drew are asked of the mods once it is built, as asking writes to Claude Code.
    crate::mods_view::ask_rows();
    page
}

pub(crate) fn chat_page(c: &Chat) -> Node {
    // A terminal or Claude's browser shown full screen takes the conversation's place, over the message box.
    let full = crate::dock::full_screen(c);
    let conversation = match full.and_then(|item| crate::dock::full_body(c, item)) {
        Some(body) => body,
        None => conversation_column(c),
    };
    // The conversation and the message box. The pane (Changes, Tasks, the dock's terminals and browser) docks beside
    // them and never covers them; where the page has no room for both it takes the page's place. The usage popover floats
    // over all of it, under the header.
    let pane = if full.is_some() { None } else { crate::pane::panel(c) };
    let in_place = full.is_none() && crate::pane::replaces_chat(c);
    let chat_nodes: Vec<Node> = vec![conversation, composer(c)];
    let (start, end) = match pane {
        Some(pane) if in_place => (vec![pane], Vec::new()),
        pane => (chat_nodes, pane.into_iter().collect()),
    };
    let size = crate::pane::width_of(c);
    let pane_open = crate::pane::open(c).is_some();
    let docked = Node::new("Split")
        .prop("defaultSize", size)
        .prop("side", "end")
        .prop("dock", true)
        // The conversation and the message box are centred columns this wide: opening the pane keeps them where they were
        // while they fit beside it, then keeps their left edge and narrows them to `COLUMN_LEAST`, and only then moves them
        // (Needs Wings 0.2.184 or later; an older one re-centres them in what the pane leaves).
        .prop("insetColumn", column_of(c) + 2 * GUTTER)
        .prop("insetLeast", COLUMN_LEAST + 2 * GUTTER)
        // Every pane is a card with its own edge (Claude's browser too): a line beside it read as a second border.
        .prop("hairline", false)
        // Closed, the pane is judged by its usual width, so a widened one doesn't make a roomy page's header keep to icons.
        // A browser tab and Changes are wide but give way: they narrow to leave the conversation its least, and take the
        // page's place only where even the usual pane wouldn't fit.
        .prop("collapseBelow", crate::pane::CHAT_LEAST + if pane_open && !crate::pane::gives_way(c) { size } else { crate::pane::NARROW })
        // The edge is dragged by the app, which tells the page once, when it is let go.
        .prop("minSize", crate::pane::MIN)
        .prop("minRest", crate::pane::CHAT_LEAST)
        .prop("resetSize", crate::pane::NARROW)
        .on("onResize", |payload| crate::pane::resized(payload["size"].as_f64().unwrap_or(f64::from(crate::pane::NARROW)) as u32))
        .on("onNarrow", |payload| crate::pane::set_narrow(payload["narrow"].as_bool().unwrap_or(false)))
        .child(Node::new("Slot").prop("name", "start").children(start))
        .child(Node::new("Slot").prop("name", "end").children(end));
    let main = vec![crate::ring::floating(c, head_steps(c, docked))];
    // No page toolbar: the tab and the project's header over it already name the place, so the card starts with a
    // header as a terminal pane's does. The dialogs, which the app draws over the whole page, and the past
    // sessions, which open over it all as Wings' own sheet, come after.
    let body = Node::new("Slot")
        .prop("name", "body")
        // Drawn in another chat's pane, whose head already names this page: one header.
        .maybe((!c.in_pane).then(|| header(c)))
        .maybe(crate::search::bar(c))
        .children(main)
        .maybe(crate::plugins_view::dialog(c))
        .maybe(crate::setup_view::dialog(c))
        .maybe(crate::skills_view::dialog(c))
        .maybe(crate::tasks_view::dialog(c))
        .maybe(crate::rewind_view::dialog(c))
        .maybe(crate::fork_view::dialog(c))
        .maybe(crate::edits_view::dialog(c))
        .maybe(crate::fork_view::header_dialog(c))
        .maybe(crate::titles_view::dialog(c))
        .maybe(crate::actions_view::message_dialog(c))
        .maybe(crate::usage_view::dialog(c))
        .maybe(crate::pictures_view::dialog_of(c))
        .maybe(crate::status_view::dialog(c))
        .maybe(crate::screens::model_dialog(c))
        .maybe(crate::help_view::dialog(c))
        .maybe(crate::pull_view::dialog(c))
        .maybe(crate::mods_view::menu(c));
    let page = Node::new("Page").prop("flush", true).on_text_scale(crate::prefs::step_text_size);
    // The shader you picked in Settings, behind the whole tab. Needs the Wings that added `gradient:ember` and the others
    // (0.2.186); an older one keeps the ground.
    let page = match &c.backdrop {
        Some(kind) => page.backdrop(kind),
        None => page,
    };
    page.child(body)
}

/// The conversation, with the prompt rail's marks over it. Flush, so the conversation scrolls on its own and the checklist
/// and the message box stay at the foot.
fn conversation_column(c: &Chat) -> Node {
    let (body, built, last) = conversation(c);
    // The prompt rail sits over them against the column's left, where the app has room for it.
    let rail = crate::rail::Rail::of(&c.session.items, &built, crate::rail::state_at());
    let body = crate::rail::watch(body, &rail, last);
    // The rail goes down to the checklist and the message box, not past them: it is laid over the conversation alone.
    let marks = crate::rail::marks(c, &rail);
    let body = stack().prop("fill", true).prop("gap", "none").child(body).key("conversation");
    let conversation = stack().prop("fill", true).prop("gap", "none").children(marks).child(body).maybe(latest(c));
    crate::search::marked(c, conversation)
}

/// Lucide's `zap`, on the fast mode button.
const FAST: [&str; 1] = ["M4 14a1 1 0 0 1-.78-1.63l9.9-10.2a.5.5 0 0 1 .86.46l-1.92 6.02A1 1 0 0 0 13 10h7a1 1 0 0 1 .78 1.63l-9.9 10.2a.5.5 0 0 1-.86-.46l1.92-6.02A1 1 0 0 0 11 14z"];

/// Whether the side panel is on the page while it is in the chat: by default, at any width, beside the conversation in a
/// wide tab and over it in a narrow one. The header's button turns it off for every chat.
fn side_shown(c: &Chat) -> bool {
    c.side_open
}

/// Whether the panel in the chat is collapsed to its rail: as you left it with the panel's own button, else collapsed while
/// the tab is narrow enough for the panel to cover the conversation, and open where it sits beside it.
pub(crate) fn side_railed(c: &Chat) -> bool {
    c.side_rail.unwrap_or(c.narrow == Some(true))
}

/// Whether the open panel sits above the conversation, in the flow: in a tab narrow enough for it to float over the conversation
/// (where it covered the first messages, a question's text and an error) and without room to set the conversation in beside it.
fn side_inline(c: &Chat) -> bool {
    c.narrow == Some(true) && side_shown(c) && !side_railed(c) && !c.inset
}

/// `nodes` in a bar of the conversation's width, which has the padding a page without one lacks.
fn in_bar(c: &Chat, nodes: impl IntoIterator<Item = Node>) -> Node {
    Node::new("Bar").prop("edge", "none").child(stack().prop("maxWidth", column_of(c)).children(nodes))
}

/// The collapsed panel's pill, in the flow above the conversation, in a tab narrow enough for the panel to float over it: at
/// the top right of the column it sat on the first message and cut its text.
fn pill_in_flow(c: &Chat) -> Option<Node> {
    if !side_shown(c) || !side_railed(c) || c.narrow != Some(true) {
        return None;
    }
    rail(c, side_sections(c, true).is_empty()).map(|pill| in_bar(c, [row().prop("justify", "end").child(pill)]).key("side-pill"))
}

/// What is alive in the session panel: a terminal Claude opened, a background task and a subagent that run.
pub fn live_in_side(c: &Chat) -> usize {
    let subagents = c.session.helper_calls().filter(|tool| c.session.runs(tool)).count();
    c.lent.iter().filter(|lent| lent.agent).count() + c.session.tasks.iter().filter(|task| task.active()).count() + subagents
}

/// How wide the page is at least for the header's words: the title, the changes, the checklist and the helpers spelled out,
/// the ring and the menu, and in the Chat view Wings' "Open in" at the row's end. Narrower, it drops its words step by step
/// (`header_drops`), down to icons and counts.
pub(crate) const HEAD_FULL: u32 = 900;

/// How many of the header's words have dropped to icons, the least needed first, in a page narrower than `head_full`:
/// 1 the plugins' status, 2 the branch too, 3 the strip as well, with the ring's numbers cut to the chat's own. The ring
/// itself always stays. The page's splits measure each step's width (`head_at`); until they have, a narrow page drops all.
fn header_drops(c: &Chat) -> u8 {
    if c.pane_narrow == Some(true) {
        return 3;
    }
    if c.narrow != Some(true) {
        return 0;
    }
    match c.head_narrow {
        [Some(false), _] => 1,
        [_, Some(false)] => 2,
        _ => 3,
    }
}

/// The header's buttons with `drops` of their words dropped (`header_drops`).
fn header_actions(c: &Chat, drops: u8) -> Node {
    let tight = drops >= 3;
    actions(c, drops, crate::pane::strip(c, tight), Some(crate::place::header_button()), crate::ring::trigger(c, tight))
}

/// Room the header keeps for the status dot and the title with its folder, and for Wings' "Open in" at the row's end.
const TITLE_ROOM: f64 = 330.0;

/// How wide the page is at least for the header with every word spelled out: `HEAD_FULL`, or more when its buttons need
/// it. Going by the page alone, a header with a long branch, a plugin's status line and the usage numbers kept its words
/// at 1,100 points, and its buttons drew over each other.
pub(crate) fn head_full(c: &Chat) -> u32 {
    head_at(c)[0]
}

/// How wide the page is at least for the header with none, one and two of its words dropped (`header_drops`). Each keeps
/// the room `HEAD_FULL` gives the whole header over its estimate, so a step is never tighter than the full header was.
pub(crate) fn head_at(c: &Chat) -> [u32; 3] {
    let need = |drops: u8| wide(&wings_plugin::ui::tree_json(header_actions(c, drops))) + TITLE_ROOM;
    let full = need(0);
    let slack = (f64::from(HEAD_FULL) - full).max(0.0);
    [full + slack, need(1) + slack, need(2) + slack].map(|width| width.ceil() as u32)
}

/// `main` under the splits that measure the page against the header's steps (`head_at`), so the header drops its words one
/// step at a time. The page's outer split (`ring::floating`) measures `head_full`. Each draws `main` alone: it holds nothing
/// else.
fn head_steps(c: &Chat, main: Node) -> Node {
    let [_, chip, branch] = head_at(c);
    [(1, branch), (0, chip)].into_iter().fold(main, |main, (step, width)| {
        Node::new("Split")
            .prop("side", "end")
            .prop("collapseBelow", width)
            .on("onNarrow", move |payload| chat::set_head_narrow(step, payload["narrow"].as_bool().unwrap_or(true)))
            .child(Node::new("Slot").prop("name", "start").child(main))
            .key(if step == 0 { "head-step-chip" } else { "head-step-branch" })
    })
}

/// About how many points `node` takes in a row: its words at the header's small size, its icons, and the padding and gaps
/// of the buttons and rows round them. An estimate, a little over rather than under, for `head_full`.
fn wide(node: &serde_json::Value) -> f64 {
    let props = &node["props"];
    let children = node["children"].as_array().map(Vec::as_slice).unwrap_or_default();
    let sum: f64 = children.iter().map(wide).sum();
    let between = |gap: f64| gap * children.len().saturating_sub(1) as f64;
    match node["type"].as_str().unwrap_or_default() {
        "#text" => node["text"].as_str().unwrap_or_default().chars().count() as f64 * 7.0,
        "Svg" => props["size"].as_f64().unwrap_or(16.0),
        "Dot" => 8.0,
        // A pill: its padding round what it holds.
        "Badge" => sum + between(4.0) + 12.0,
        // Only the trigger shows in the row; the rows open under it.
        "Menu" => children.first().map_or(0.0, wide),
        "Button" if props["size"] == "icon-sm" => 28.0,
        "Button" => sum + between(4.0) + 18.0,
        "Row" => sum + between(match props["gap"].as_str() { Some("xs") => 2.0, Some("s") => 4.0, Some("m") => 8.0, Some("l") => 12.0, _ => 0.0 }),
        "Stack" => {
            let most = children.iter().map(wide).fold(0.0, f64::max);
            props["maxWidth"].as_f64().map_or(most, |max| most.min(max))
        }
        _ => sum,
    }
}

/// The header's buttons, right of the title.
fn actions(c: &Chat, drops: u8, strip: Option<Node>, switcher: Option<Node>, ring: Option<Node>) -> Node {
    // A line between the strip and the ring and one before the menu, each only with something on both sides: with no ring
    // two lines stood side by side.
    let account = ring.is_some() || switcher.is_some();
    let (between, before_menu) = (strip.is_some() && account, strip.is_some() || account);
    row()
        .prop("gap", "xs")
        .prop("align", "center")
        // Only a Claude Code update shows here; the version itself is a row of the menu.
        .maybe(crate::claude_version::pill(true, crate::fork_view::busy(c)))
        .maybe(crate::mods_view::status_chip(c, drops >= 1))
        .maybe(remote_button(c))
        // What changed, the checklist and the helpers, each opening its pane; then the account's ring with the context use.
        .maybe(strip)
        .maybe(between.then(hairline))
        .maybe(switcher)
        .maybe(ring)
        .maybe(before_menu.then(hairline))
        .child(more_menu(c))
}

fn header(c: &Chat) -> Node {
    let name = chat::name(c).unwrap_or_else(|| "Chat".into());
    if let Some(item) = crate::dock::full_screen(c) {
        return crate::dock::header(c, item, &name, more_menu(c));
    }
    // The folder and branch, muted beside the title and in its hover.
    let place = (!c.folder.is_empty()).then(|| c.branch.as_ref().map_or_else(|| c.folder.clone(), |branch| format!("{} · {branch}", c.folder)));
    let hover = place.as_ref().map_or_else(|| name.clone(), |place| format!("{name}\n{place}"));
    let drops = header_drops(c);
    let switcher = Some(crate::place::header_button());
    let title = row()
        .prop("gap", "m")
        .prop("align", "center")
        .prop("grow", true)
        // The app's status dot before the title, as a terminal pane's header has it.
        .child(Node::new("Dot").prop("state", c.agent.as_ref().map_or("idle", |agent| agent.0.as_str())))
        // The title opens the menu of the project's tabs.
        .child(crate::title_menu::title(c, &name, &hover))
        // The folder and branch in muted text beside the title, as the board has them.
        .maybe(place.as_ref().map(|place| muted(place.as_str()).prop("size", "small").prop("truncate", true).prop("title", hover.as_str()).key("place")))
        .maybe(c.agent_type.as_ref().map(|agent| badge(format!("@{agent}"), Some("info")).prop("title", "Claude Code runs as this agent. Changing it restarts the chat, from the picker before the first message")));
    // The board's header: the status dot, the title with its place beside it, then the strip of panes, the account ring and the
    // "…" menu. The version, the view mode, search, Past sessions and New chat are rows of that menu (their shortcuts stay on the
    // rows); Remote Control shows only while it is on or turning on, as its state matters.
    let actions = actions(c, drops, crate::pane::strip(c, drops >= 3), switcher, crate::ring::trigger(c, drops >= 3));
    Node::new("Bar").prop("variant", "slim").child(row().prop("gap", "m").prop("align", "center").child(title).child(actions))
}

/// A thin vertical line between two groups of the header's buttons.
fn hairline() -> Node {
    Node::new("Svg")
        .prop("viewBox", "0 0 10 10")
        .prop("size", 10)
        .prop("tone", "muted")
        .prop("fill", "none")
        .prop("stroke", "currentColor")
        .prop("strokeWidth", 1)
        .prop("shapes", vec![serde_json::json!(["line", { "x1": 5, "y1": 0, "x2": 5, "y2": 10, "opacity": 0.5 }])])
}

/// Lucide's `history`, `repeat`, `message-square`, `lightbulb`, `list` and `info`, on the More menu's rows.
const HISTORY: [&str; 3] = ["M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8", "M3 3v5h5", "M12 7v5l4 2"];
const REPEAT: [&str; 4] = ["m17 2 4 4-4 4", "M3 11v-1a4 4 0 0 1 4-4h14", "m7 22-4-4 4-4", "M21 13v1a4 4 0 0 1-4 4H3"];
const MESSAGE_SQUARE: [&str; 1] = ["M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"];
const LIGHTBULB: [&str; 3] = ["M15 14c.2-1 .7-1.7 1.5-2.5 1-.9 1.5-2.2 1.5-3.5A6 6 0 0 0 6 8c0 1 .2 2.2 1.5 3.5.7.7 1.3 1.5 1.5 2.5", "M9 18h6", "M10 22h4"];
const LIST: [&str; 6] = ["M3 5h.01", "M3 12h.01", "M3 19h.01", "M8 5h13", "M8 12h13", "M8 19h13"];
const INFO: [&str; 3] = ["M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0", "M12 16v-4", "M12 8h.01"];

/// The picture in front of a More menu row's text, 16 points, which Wings draws muted in its own menu icon column (an older
/// Wings leaves it out and shows the text).
pub(crate) fn menu_glyph(paths: &[&str]) -> Node {
    icon(24, 2.0, paths).prop("size", 16)
}

/// The More menu row named `label`'s icon, none for a row that is not in it.
fn menu_icon(label: &str) -> Option<Node> {
    let paths: &[&str] = match label {
        "New chat" => &icons::PLUS,
        "Past sessions" => &HISTORY,
        "Search" | "Close search" => &icons::SEARCH,
        "Session details" | "Hide session details" => &icons::PANEL_RIGHT,
        "Rename session" => &icons::PENCIL,
        "Fork session" => &crate::fork_view::FORK,
        "Continue by itself after a limit" | "Stop continuing after a limit" => &REPEAT,
        "Switch branch" => &crate::branch::BRANCH,
        "Pull request" => &crate::pull_view::PR_ICON,
        "Side chat" => &MESSAGE_SQUARE,
        "Remote Control" => &PHONE,
        "Chat settings" => &icons::SETTINGS,
        label if label.starts_with("Open in ") => &crate::open_in::CODE,
        _ => return None,
    };
    Some(menu_glyph(paths))
}

/// A row of a menu: a button named by its text, with its icon where it has one.
pub(crate) fn menu_item(label: &str, on_click: impl Fn() + 'static) -> Node {
    let item = Node::new("Button").key(label).on("onClick", move |_| on_click()).text(label);
    match menu_icon(label) {
        Some(glyph) => item.child(glyph),
        None => item,
    }
}

/// The More menu's icon for a view mode row.
pub(crate) fn mode_glyph(name: &str) -> Node {
    match name {
        "Thinking" => menu_glyph(&LIGHTBULB),
        "Verbose" => menu_glyph(&LIST),
        _ => menu_glyph(&MESSAGE_SQUARE),
    }
}

/// The More menu's icon for the Claude Code version row.
pub(crate) fn version_glyph() -> Node {
    menu_glyph(&INFO)
}

/// The header's "…" menu: what the session and the page need now and then. The Claude Code version, the view mode, search, Past
/// sessions and New chat were buttons of the header; their shortcuts are on these rows, and a tab in the Terminals view, whose
/// header is the only place for them, reaches them here. Remote Control is a row while it is off.
fn more_menu(c: &Chat) -> Node {
    let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").prop("label", "More").prop("title", "More: past sessions, view, rename, fork and settings").child(icon(24, 2.0, &ELLIPSIS).prop("size", 16));
    let (new_chat, new_chat_title) = match (c.home.is_some(), chat::in_use(c)) {
        (true, _) => ("New project chat", "Another chat of this project, in a new tab, with threads of its own"),
        (false, true) => ("New chat", "New chat in a new tab, this one keeps running"),
        (false, false) => ("New chat", "New chat"),
    };
    let items: Vec<Node> = [
        Some(menu_item(new_chat, chat::new_chat).prop("title", new_chat_title).shortcut("cmd-shift-n")),
        Some(menu_item("Past sessions", chat::open_past).shortcut("cmd-y")),
        Some(crate::search::menu_item(c)),
        remote_item(c),
        session_item(c),
        crate::titles_view::menu_item(c),
        crate::fork_view::menu_item(c),
        crate::auto_continue::menu_item(c),
        crate::branch::menu_item(c),
    ]
    .into_iter()
    .flatten()
    .chain(crate::view_mode::mode_items(c))
    .chain(crate::open_in::menu_items(c))
    .chain(crate::claude_version::menu_item())
    .chain([menu_item("Chat settings", chat::open_settings)])
    .collect();
    wings_plugin::ui::menu(trigger, items, true)
}

/// The More menu's row for the Session pane, which holds what the side panel's card did besides the changes, the checklist and
/// the helpers. Only where it has something to show, or is open.
fn session_item(c: &Chat) -> Option<Node> {
    use crate::pane::Pane;
    if !(crate::pane::has(c, Pane::Session) || c.pane == Some(Pane::Session)) {
        return None;
    }
    let open = c.pane == Some(Pane::Session);
    Some(menu_item(if open { "Hide session details" } else { "Session details" }, || crate::pane::toggle(Pane::Session)))
}

/// Said once under a new chat's prompt: the moving background can be turned plain in Settings.
fn background_hint() -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("wrap", true)
        .child(muted("Prefer a plain background? Change it in Settings, top right."))
        .child(button("Open Settings", "outline", false, chat::open_settings_from_hint).prop("size", "sm"))
        .child(button("Got it", "ghost", false, chat::dismiss_background_hint).prop("size", "sm"))
        .key("background-hint")
}

fn column(c: &Chat) -> Node {
    stack().prop("gap", "l").prop("maxWidth", column_of(c))
}

/// How much room the usage pills floating over the conversation's top take: their 26 points and a gap under them.
const PILLS_ROOM: u32 = 34;

/// The column's first child, empty, so the column's gap sits above the first message: the slim header has no room under it,
/// and the scroll keeps none at its top, so the message touched the header.
fn top_of(_c: &Chat) -> Node {
    stack().key("top")
}

/// The conversation, or what shows before it has any, with where each of your messages is among the children of its column,
/// as (item, child), oldest first, and the column's last child.
fn conversation(c: &Chat) -> (Node, Vec<(usize, usize)>, usize) {
    let walk = c.session.walk();
    if walk.end == 0 && c.session.live.is_empty() {
        let body = match (crate::trust::card(c), &c.state) {
            (Some(card), _) => card,
            (None, State::Starting) => loading(),
            (None, State::Failed(why)) => crate::signin::failed_line(why, c),
            // A new chat's prompt sits in the middle of the conversation, over a soft glow. Needs Wings 0.2.58. Over a
            // shader it goes without, so one backdrop moves behind it, not two.
            _ => {
                let new = match c.provider.as_deref() {
                    None => empty("What should Claude do?", "It works in this folder with your Claude Code setup, and asks here before it does anything you haven't allowed."),
                    Some(provider) => empty(&format!("What should {} do?", crate::link::agent_name(Some(provider))), "It works in this folder, and asks here before it does anything you haven't allowed."),
                };
                let new = new.prop("fill", true);
                // Under the title: the agent to run it with, and the hint about the background.
                let under: Vec<Node> = crate::agents::choice(c).into_iter().chain((c.background_hint && c.backdrop.is_some()).then(background_hint)).collect();
                let new = if under.is_empty() { new } else { new.child(slot("children", stack().prop("gap", "m").prop("align", "center").children(under))) };
                let new = if c.backdrop.is_some() { new } else { new.prop("backdrop", "glow") };
                return (new, Vec::new(), 0);
            }
        };
        // The same empty first child as the conversation has: its gap keeps a failure's banner clear of the header.
        return (Node::new("Scroll").child(column(c).child(top_of(c)).child(body)), Vec::new(), 0);
    }
    let (end, newest) = (end_of(c), c.until.is_none());
    let (window, _) = window(c, &walk, end, walk.back(end, c.shown));
    let first = window.last().map_or(end, |block| block.start);
    let mut blocks = Vec::new();
    let mut prompts: Vec<(usize, usize)> = Vec::new();
    let mut placed: Vec<(usize, usize, usize)> = Vec::new();
    for block in window {
        blocks.extend(block.edited);
        placed.push((block.start, block.end, blocks.len()));
        if matches!(c.session.row_at(block.start), Some(Row::Message { .. })) {
            prompts.push((block.start, blocks.len()));
        }
        blocks.push(block.node);
    }
    // Counted from the newest back while the blocks were collected, so they turn round with them.
    let built = blocks.len();
    blocks.reverse();
    // A fork says where it came from, at the top.
    let forked = c.forked_from.as_ref().map(|from| muted(format!("Forked from {}", truncate(from, 80))).prop("size", "small").key("forked"));
    let top = top_of(c);
    let lead = 1 + usize::from(forked.is_some());
    let prompts: Vec<(usize, usize)> = prompts.into_iter().rev().map(|(item, back)| (item, lead + built - 1 - back)).collect();
    crate::rail::place(placed.into_iter().map(|(start, end, back)| (start, end, lead + built - 1 - back)).collect());
    let mut nodes: Vec<Node> = std::iter::once(top).chain(forked).chain(blocks).collect();
    // Reading an older part, what Claude does now isn't here: it shows once you are back at the newest.
    if newest {
        newest_end(c, &mut nodes);
    }
    let last = nodes.len().saturating_sub(1);
    // A right-click on a message, a link or a code block opens a menu with what mods add to it.
    let column = column(c).prop("enter", "rise").on("onContextMenu", |payload| crate::mods_view::open_menu(payload)).children(nodes);
    // Wings says when the view leaves the end, so the arrow back to the latest shows on any scroll up.
    let scroll = Node::new("Scroll").prop("follow", "end").prop("textScale", c.text_scale as f64).on("onFollow", |payload| {
        let away = payload["following"] == false;
        chat::with(|c| c.scrolled_up = away)
    }).child(column);
    // Older items load as you scroll up to them, and newer ones as you scroll back down.
    let scroll = match first > 0 {
        true => scroll.on("onReachStart", |_| chat::with(show_older)),
        false => scroll,
    };
    let scroll = match newest {
        true => scroll,
        false => scroll.on("onReachEnd", |_| chat::with(show_newer)),
    };
    (scroll, prompts, last)
}

/// What follows the newest item: what an MCP server asks you, what Claude is writing or doing, and how the session ended.
fn newest_end(c: &Chat, nodes: &mut Vec<Node>) {
    // What an MCP server asks you waits at the foot, where Claude's own questions do.
    nodes.extend(crate::elicitation_view::cards(c));
    nodes.extend(crate::refusal_view::cards(c));
    nodes.extend(crate::dialogs_view::cards(c));
    // A call auto mode blocked asks you here too, newest first.
    nodes.extend(crate::blocked::foot(c));
    // And what another session sent that Claude Code holds back.
    nodes.extend(crate::held_view::cards(c));
    // A hit usage limit, once the turn that hit it is over.
    nodes.extend(crate::limit_view::card(c));
    nodes.extend(crate::trust::card(c));
    nodes.extend(crate::signin::status(c));
    if !c.session.live.is_empty() {
        let live = crate::edits_view::prose_in("live", &c.session.live, c);
        let live = if live.count() > BUDGET / 4 { text(truncate(&c.session.live, 20_000)) } else { live };
        nodes.push(live.key("live"));
    } else if c.session.thinking || (c.session.working && !asking(c)) {
        // The app adds how long it has been and counts it up: "Calling wings · 16s".
        // The helpers are listed in the strip over the message box, which also has the Stop.
        let status = {
            // A mod may draw the line, or reword it.
            let (drawn, said) = crate::mods_view::spinner(c);
            let what = said.unwrap_or_else(|| if c.doing.0.is_empty() { "Working".to_owned() } else { c.doing.0.clone() });
            // "Retrying in 5s" already names a time: the elapsed counter beside it would be a second timer.
            let retrying = what.starts_with("Retrying in ");
            let line = match drawn {
                Some(drawn) => drawn,
                // Cut short, so a long command gives way to its Run in background button rather than pushing it
                // past the column's edge.
                None if retrying => text(what).prop("tone", "muted").prop("shimmer", true).prop("truncate", true),
                None => text(what).prop("tone", "muted").prop("shimmer", true).prop("truncate", true).prop("since", c.doing.1),
            };
            // "Working · 16s" and then "· 2.1k tokens": what Claude has written this turn, thinking included.
            let tokens = crate::spend::live_tokens(c.session.meter.tokens()).map(|said| text(format!("· {said}")).prop("tone", "muted"));
            row().prop("gap", "s").prop("align", "center").child(line).maybe(tokens).maybe(crate::actions_view::status_button(c))
        };
        nodes.push(status.key("working"));
    }
    match &c.state {
        State::Failed(why) => nodes.push(crate::signin::failed_line(why, c).key("ended")),
        State::Ended if c.thread_stopped => nodes.push(muted("Its project chat stopped this thread. Send a message to go on.").key("ended")),
        State::Ended => nodes.push(muted(format!("{} ended. Start a new chat, or pick a past session, to go on.", c.provider.as_deref().map_or_else(|| "Claude Code".to_owned(), |provider| crate::link::agent_name(Some(provider))))).key("ended")),
        _ => {}
    }
}

/// One block of the conversation: an item, or a run of tool calls, from `start` to before `end`, with the card of the
/// files its turn changed when it ends one.
pub(crate) struct Block {
    pub start: usize,
    pub end: usize,
    node: Node,
    edited: Option<Node>,
}

impl Block {
    fn size(&self) -> usize {
        self.node.count() + self.edited.as_ref().map_or(0, Node::count)
    }
}

/// The block of the rows `walk` walks that ends before `end`, not reaching before `from`, and where it starts: `from`, with
/// none, when no row is left. None for one that shows nothing.
fn block_before(c: &Chat, walk: &Walk, end: usize, from: usize) -> (usize, Option<Block>) {
    let Some(mut start) = walk.before(end).filter(|at| *at >= from) else {
        return (from, None);
    };
    let earlier = |at: usize, like: fn(&Chat, usize) -> bool| walk.before(at).filter(|before| *before >= from && like(c, *before));
    while joins(c, start)
        && let Some(before) = earlier(start, joins)
    {
        start = before;
    }
    while quiet(c, start)
        && let Some(before) = earlier(start, quiet)
    {
        start = before;
    }
    while acts(c, start)
        && let Some(before) = earlier(start, acts)
    {
        start = before;
    }
    let node = match joins(c, start) {
        true => joined(c, walk, start, end, true),
        // Claude's actions one after another share a card, a line each.
        false if acts(c, start) => Some(actions_card(walk, start, end, c)),
        // Two or more background tasks and approvals in a row are one line.
        false if walk.within(start, end).nth(1).is_some() && quiet(c, start) => Some(quiet_run(walk, start, end, c)),
        false => c.session.row_at(start).and_then(|row| item_node(start, row, c, true)),
    };
    let node = node.map(|node| placed(c, start, end, node));
    // A turn that changed files ends with a card of them, after its last item.
    let edited = c.session.turn_ending_at(end).map(|(from, turn)| crate::edits_view::card_of(c, from, end, &turn));
    // The footer row ("Worked for") goes under the changes card, so the two swap places in the block.
    let (node, edited) = match (node, edited) {
        (Some(footer), Some(card)) if matches!(c.session.row_at(start), Some(Row::Worked(..))) => (Some(card), Some(footer)),
        (node, edited) => (node, edited),
    };
    (start, node.map(|node| Block { start, end, node, edited }))
}

/// `node`, the block of the items `start..end`, with what search and mods put on it.
fn placed(c: &Chat, start: usize, end: usize, node: Node) -> Node {
    crate::mods_view::placed_after(c, start, end, crate::search::mark(c, start, end, node))
}

/// The cards waiting on you in the turn that ends at `end`, not before `from`, newest first: each at the end of its turn,
/// after what the turn's entries show. Nothing when no turn ends there.
fn cards_ending(c: &Chat, end: usize, from: usize) -> Vec<Block> {
    let walk = c.session.walk();
    let yours = |at: usize| matches!(c.session.row_at(at), Some(Row::Message { .. }));
    if end < walk.end && !yours(end) {
        return Vec::new();
    }
    let turn = walk.within(0, end).rev().find(|at| yours(*at)).map_or(0, |at| at + 1).max(from);
    c.session
        .cards(turn, end)
        .rev()
        // A helper's card is in the Helpers strip, under "Needs you".
        .filter(|(_, ask)| ask.helper.is_none())
        .filter_map(|(at, ask)| ask_node(ask, c).map(|node| Block { start: at, end, node: placed(c, at, at + 1, node.key(c.row_key(at))), edited: None }))
        .collect()
}

/// The items from `start` to before `end` that `joins` puts together: one run line of their calls and the thoughts between
/// them, or the thoughts alone when no call is beside them. `rewind` as `item_node` takes it.
pub(crate) fn joined(c: &Chat, walk: &Walk, start: usize, end: usize, rewind: bool) -> Option<Node> {
    let rows: Vec<usize> = walk.within(start, end).collect();
    let parts: Vec<RunPart> = rows
        .iter()
        .filter_map(|&at| match c.session.row_at(at) {
            Some(Row::Call(tool)) => Some(RunPart::Call(tool)),
            Some(Row::Thought(said, ms)) => Some(RunPart::Thought(at, said, ms)),
            _ => None,
        })
        .collect();
    if parts.iter().any(|part| matches!(part, RunPart::Call(_))) {
        return Some(run(start, &parts, c));
    }
    // Thoughts with no call beside them stay their own lines.
    let mut nodes: Vec<Node> = rows.iter().filter_map(|&at| c.session.row_at(at).and_then(|row| item_node(at, row, c, rewind))).collect();
    match nodes.len() {
        0 | 1 => nodes.pop(),
        _ => Some(stack().prop("gap", "s").children(nodes)),
    }
}

/// A finished turn's work: its rows from after your message (`start`) to before its answer (`answer`), the last reply of the
/// turn, and the "Worked for" row that ends it (`worked`). Shut, its runs, thoughts and the rest of what Claude did fold
/// under one line that says how long Claude worked, and what Claude wrote on the way stays, so the conversation reads as
/// your messages and everything Claude said.
pub(crate) struct Work {
    pub start: usize,
    pub answer: usize,
    pub worked: usize,
}

/// A message Claude answers: yours, a subagent's report, one sent from elsewhere or added in your name, or an action you
/// allowed. It starts a turn and stays out of the turn's work.
fn said_to_claude(row: &Row) -> bool {
    matches!(row, Row::Message { .. } | Row::Report { .. } | Row::Note(..) | Row::Allowed(..))
}

/// A row a turn starts after: a message Claude answers, how the turn before it ended, or a line across the conversation (a
/// scheduled run, a compaction).
fn turn_edge(row: &Row) -> bool {
    said_to_claude(row) || matches!(row, Row::Worked(..) | Row::Stopped | Row::Divider(_))
}

/// Whether a turn's work starts after the row at `at`: a turn's edge, or a background task that ended between turns, which
/// is what Claude starts a turn of its own for, with no message. One that ends while Claude works is part of the work.
fn starts_after(c: &Chat, walk: &Walk, at: usize) -> bool {
    match c.session.row_at(at) {
        Some(Row::Job(_)) => walk.before(at).is_some_and(|before| starts_after(c, walk, before)),
        Some(row) => turn_edge(&row),
        None => false,
    }
}

/// The work of the finished turn whose answer is the reply at `answer`. None when it isn't the last reply of a turn that ended
/// with a "Worked for" row, or nothing came before it in its turn.
pub(crate) fn work_before(c: &Chat, walk: &Walk, answer: usize) -> Option<Work> {
    if !matches!(c.session.row_at(answer), Some(Row::Reply(_))) {
        return None;
    }
    let worked = c.session.rows_in(answer + 1..).find_map(|(at, row)| match row {
        Row::Worked(..) => Some(Some(at)),
        Row::Reply(_) => Some(None),
        row if turn_edge(&row) => Some(None),
        _ => None,
    })??;
    let edge = c.session.rows_in(..answer).rev().find_map(|(at, _)| starts_after(c, walk, at).then_some(at))?;
    let start = walk.after(edge);
    (start < answer).then_some(Work { start, answer, worked })
}

/// The work of the finished turn whose rows start at `start`, as `work_before` finds it from its answer.
pub(crate) fn work_from(c: &Chat, walk: &Walk, start: usize) -> Option<Work> {
    if !walk.before(start).is_some_and(|edge| starts_after(c, walk, edge)) || starts_after(c, walk, start) {
        return None;
    }
    let mut answer = None;
    for (at, row) in c.session.rows_in(start..) {
        match row {
            Row::Reply(_) => answer = Some(at),
            Row::Worked(..) => return answer.filter(|answer| *answer > start).map(|answer| Work { start, answer, worked: at }),
            row if turn_edge(&row) => return None,
            _ => {}
        }
    }
    None
}

/// The work of the finished turn that holds the row at `at` before its answer, if one does.
pub(crate) fn work_of(c: &Chat, walk: &Walk, at: usize) -> Option<Work> {
    let edge = c.session.rows_in(..at).rev().find_map(|(at, _)| starts_after(c, walk, at).then_some(at))?;
    work_from(c, walk, walk.after(edge)).filter(|work| at < work.answer)
}

/// What a turn's work is kept open by, among the open runs: its "Worked for" row's entry.
pub(crate) fn work_key(c: &Chat, work: &Work) -> String {
    format!("work-{}", c.row_key(work.worked))
}

/// Whether a finished turn's work shows. It starts as runs do: shut, and open in Verbose when runs start open. The Thinking
/// mode, which shows what Claude thought, starts it open too.
pub(crate) fn work_open(c: &Chat, work: &Work) -> bool {
    let shown = (c.detailed && c.opens.get(Kind::Steps)) || (!c.detailed && c.show_thinking);
    prefs::is_open(shown, c.open_steps.contains(&work_key(c, work)))
}

/// The line a finished turn's work folds under, over its answer: "Worked for 1m 12s", with what the turn spent as the
/// footer said it before. A click opens the work where it was, and shuts it again.
fn work_line(work: &Work, open: bool, c: &Chat) -> Node {
    let (said, hover) = match c.session.row_at(work.worked) {
        Some(Row::Worked(ms, spend)) => crate::spend::worked(&took(ms), &spend, c.session.meter.per_token),
        _ => ("Worked".to_owned(), None),
    };
    let words = text(said).prop("tone", "muted").prop("truncate", true);
    let words = match hover {
        Some(hover) => words.prop("title", hover),
        None => words,
    };
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("grow", true)
        .child(words)
        .child(icon(24, 2.0, if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 14).prop("tone", "muted"));
    let key = work_key(c, work);
    list_button([head], { let key = key.clone(); move || chat::toggle_work(&key) }).prop("title", if open { "Hide the work" } else { "Show the work" }).key(key)
}

/// The blocks of a finished turn's shut work that ends at its answer, `at`, not reaching before `from`, newest first, and
/// where they start: each reply Claude wrote on the way, up to the next, under the "Worked for" line the rest folds into.
/// None when no turn's work ends there, or it shows open.
fn shut_work(c: &Chat, walk: &Walk, at: usize, from: usize) -> Option<(usize, Vec<Block>)> {
    let work = work_before(c, walk, at).filter(|work| !work_open(c, work))?;
    let start = work.start.max(from);
    let (mut blocks, mut end) = (Vec::new(), at);
    for reply in walk.within(start, at).rev() {
        let Some(row @ Row::Reply(_)) = c.session.row_at(reply) else {
            continue;
        };
        if let Some(node) = item_node(reply, row, c, true) {
            blocks.push(Block { start: reply, end, node: placed(c, reply, end, node), edited: None });
            end = reply;
        }
    }
    blocks.push(Block { start, end, node: placed(c, start, end, work_line(&work, false, c)), edited: None });
    Some((start, blocks))
}

/// The blocks the page shows of what ends before `end`, newest first: from there back to `from` until the page's budget is
/// spent, so a long session's other items stay out of it. Says whether the budget cut them short of `from`.
pub(crate) fn window(c: &Chat, walk: &Walk, end: usize, from: usize) -> (Vec<Block>, bool) {
    let (mut blocks, mut spent, mut at) = (Vec::new(), 0, end);
    let budget = budget(c);
    while at > from {
        let mut made = cards_ending(c, at, from);
        let (start, shown) = match shut_work(c, walk, at, from) {
            Some(shut) => shut,
            None => {
                let (start, block) = block_before(c, walk, at, from);
                (start, block.into_iter().collect())
            }
        };
        at = start;
        made.extend(shown);
        // Over an open turn's work, once its first block is in: the line that shuts it.
        made.extend(work_from(c, walk, at).filter(|work| work_open(c, work)).map(|work| Block { start: at, end: at, node: work_line(&work, true, c), edited: None }));
        for block in made {
            let size = block.size();
            if spent + size > budget {
                // The newest item always shows, as plain text when it is too big to lay out.
                if blocks.is_empty() {
                    blocks.push(Block { node: plain(block.start, c), edited: None, ..block });
                }
                return (blocks, true);
            }
            spent += size;
            blocks.push(block);
        }
    }
    (blocks, false)
}

/// Where the conversation the page shows ends: at the newest item, or where an older part you are reading ends.
pub(crate) fn end_of(c: &Chat) -> usize {
    let len = c.session.walk().end;
    c.until.map_or(len, |until| until.min(len))
}

/// The end of the blocks from `start` on that make about `size` nodes, at least one: what to show after `start`.
fn forward(c: &Chat, walk: &Walk, start: usize, size: usize) -> usize {
    let (mut at, mut spent) = (walk.from(start), 0);
    while at < walk.end && spent < size {
        // A finished turn's shut work is its line and its replies, up to its answer.
        if let Some(work) = work_from(c, walk, at).filter(|work| !work_open(c, work)) {
            spent += shut_work(c, walk, work.answer, at).map_or(1, |(_, blocks)| blocks.iter().map(Block::size).sum());
            at = work.answer;
            continue;
        }
        let mut last = at;
        loop {
            let next = walk.after(last);
            if next < walk.end && ((joins(c, at) && joins(c, next)) || (quiet(c, at) && quiet(c, next)) || (acts(c, at) && acts(c, next))) {
                last = next;
            } else {
                break;
            }
        }
        let end = walk.after(last);
        spent += block_before(c, walk, end, at).1.map_or(0, |block| block.size());
        at = end;
    }
    at
}

/// Shows the conversation up to `end`, or to the newest item, from as far back as the page has room for.
fn show_until(c: &mut Chat, end: usize) {
    let walk = c.session.walk();
    let len = walk.end;
    c.shown = walk.within(0, end).count();
    c.until = (end < len).then_some(end);
}

/// Scrolled to the top of what shows: older items come in, and where the page has no room for them, the newest of what
/// shows goes to make it. What shows ends then where the older half of it does, so what you read stays.
pub fn show_older(c: &mut Chat) {
    let walk = c.session.walk();
    let end = end_of(c);
    let (shown, cut) = window(c, &walk, end, walk.back(end, c.shown));
    let Some(oldest) = shown.last().filter(|_| cut) else {
        c.shown += PAGE;
        return;
    };
    let (mut kept, mut until) = (0, end);
    for block in shown.iter().rev() {
        kept += block.size();
        until = block.end;
        if kept >= BUDGET / 2 {
            break;
        }
    }
    // What is kept is too big to leave room for anything older: what shows ends where it starts instead.
    if window(c, &walk, until, 0).0.last().is_none_or(|block| block.start >= oldest.start) {
        until = oldest.start;
    }
    show_until(c, until);
}

/// Scrolled to the end of an older part: newer items come in, half a page of them, and the oldest of what shows goes.
pub fn show_newer(c: &mut Chat) {
    let walk = c.session.walk();
    let end = end_of(c);
    let until = forward(c, &walk, end, BUDGET / 2);
    show_until(c, until);
}

/// Shows the newest items, as when the chat opened, and scrolls to them.
pub fn show_latest(c: &mut Chat) {
    c.until = None;
    c.scrolled_up = false;
    c.shown = PAGE;
    crate::rail::to_end();
}

/// Brings the item at `item` (a message of yours, which starts a block) into what shows, with half a page after it.
pub fn show_item(c: &mut Chat, item: usize) {
    let walk = c.session.walk();
    let end = end_of(c);
    let (shown, _) = window(c, &walk, end, walk.back(end, c.shown));
    if item < end && shown.last().is_some_and(|block| block.start <= item) {
        return;
    }
    let until = forward(c, &walk, item, BUDGET / 2);
    let (shown, after) = (c.shown, walk.within(item, walk.end).count());
    show_until(c, until);
    if c.until.is_none() {
        c.shown = shown.max(after);
    }
}

/// A row that folds into the line of the tool calls around it: a call that isn't drawn as a card of its own.
pub(crate) fn folds(row: &Row) -> bool {
    matches!(row, Row::Call(tool @ Tool { detail, .. }) if !matches!(detail, Detail::Findings(_) | Detail::Shared(_) | Detail::Browsed(_)) && !is_act(tool))
}

/// Whether a call is one of Claude's actions, a line of the card the actions around it share: an issue written, a `gh`
/// command, a message to another agent.
fn is_act(tool: &Tool) -> bool {
    matches!(tool.detail, Detail::Peer(_)) || crate::issue_card::is_card(tool) || crate::forge_call::is_card(tool)
}

/// Whether the item at `at` is one of Claude's actions.
pub(crate) fn acts(c: &Chat, at: usize) -> bool {
    matches!(c.session.row_at(at), Some(Row::Call(tool)) if is_act(tool))
}

/// The line of the action `tool` at `at`, None for a call that is no action.
fn act_of(at: usize, tool: &Tool, c: &Chat) -> Option<Node> {
    match &tool.detail {
        Detail::Peer(call) => Some(crate::peers::line_of(tool, call, at, c)),
        _ if crate::issue_card::is_card(tool) => Some(crate::issue_card::line_of(tool, at, c)),
        _ if crate::forge_call::is_card(tool) => Some(crate::forge_card::line_of(tool, at, c)),
        _ => None,
    }
}

/// The actions from `start` to before `end` as one card, a line each, split by hairlines.
fn actions_card(walk: &Walk, start: usize, end: usize, c: &Chat) -> Node {
    let lines = walk.within(start, end).filter_map(|at| match c.session.row_at(at) {
        Some(Row::Call(tool)) => act_of(at, tool, c).map(|line| line.key(c.row_key(at))),
        _ => None,
    });
    rows_card(lines).key(c.row_key(start))
}

/// Lucide's `arrow-up-right`, the mark of the button that opens what an action's line names.
const OPEN_MARK: [&str; 2] = ["M7 7h10v10", "M7 17 17 7"];

/// The button at the end of an action's line that opens what it names: `label` says what, `title` where it opens.
pub(crate) fn open_mark(label: &str, title: &str, key: String, on_click: impl Fn() + 'static) -> Node {
    icon_button(label, &OPEN_MARK, on_click).prop("title", title).key(key)
}

/// An action's line: `head`, and under it, in line with the head's words, what the action said that is worth reading (a
/// note, a message, the failing checks).
pub(crate) fn act_line(head: Node, under: Option<Node>) -> Node {
    stack().prop("gap", "xs").child(head).maybe(under.map(|under| row().prop("gap", "s").child(lead(stack())).child(stack().prop("grow", true).child(under))))
}

/// Whether the item at `at` of the conversation is drawn in a run of tool calls: what `folds`, and a thought, which is a
/// row among the calls in every view mode. A "Thought for 2s" line between two runs split them into two lines, so a busy
/// turn was a column of alternating thought and run lines.
pub(crate) fn joins(c: &Chat, at: usize) -> bool {
    match c.session.row_at(at) {
        Some(Row::Thought(..)) => true,
        row => row.as_ref().is_some_and(folds),
    }
}

/// Whether the run of calls that starts at `first` shows open: as runs start in the view mode, or, when it holds a thought
/// (`thinks`), as thoughts start, so Thinking still shows what Claude thought. A click flips it.
pub(crate) fn run_open(c: &Chat, first: usize, thinks: bool) -> bool {
    let shown = (c.detailed && c.opens.get(Kind::Steps)) || (thinks && crate::folds::is_open(c, Kind::Thought, false));
    prefs::is_open(shown, c.open_steps.contains(&c.step_key(first)))
}

/// Whether the run of calls that starts at `first` holds a thought.
pub(crate) fn run_thinks(c: &Chat, walk: &Walk, first: usize) -> bool {
    let mut at = first;
    while at < walk.end && joins(c, at) {
        if matches!(c.session.row_at(at), Some(Row::Thought(..))) {
            return true;
        }
        at = walk.after(at);
    }
    false
}

/// Whether the item at `at` is a notice that folds into the line of the ones around it: a background task that ended
/// without failing, an approval of yours, and an action auto mode blocked that nothing waits on. A failed task and a block
/// still waiting for your Allow stay lines of their own, where you see them.
pub(crate) fn quiet(c: &Chat, at: usize) -> bool {
    match c.session.row_at(at) {
        Some(Row::Job(done)) => !done.failed(),
        Some(Row::Allowed(..)) => true,
        Some(Row::Notice(said)) => said.starts_with("Auto mode blocked") && !crate::blocked::pending(at, said, c),
        _ => false,
    }
}

/// A run of `quiet` notices from `first` to before `end` as one line, "9 background tasks finished · 3 approvals", which
/// opens to the notices as each is drawn alone. Its state is a run's (`open_steps`, by its first item), so Compact starts it
/// shut and Detailed open. Shut, its notices aren't built at all.
fn quiet_run(walk: &Walk, first: usize, end: usize, c: &Chat) -> Node {
    let rows: Vec<usize> = walk.within(first, end).collect();
    let shown: Vec<Row> = rows.iter().filter_map(|at| c.session.row_at(*at)).collect();
    let tasks = shown.iter().filter(|row| matches!(row, Row::Job(_))).count();
    let approvals = shown.iter().filter(|row| matches!(row, Row::Allowed(..))).count();
    let blocks = shown.iter().filter(|row| matches!(row, Row::Notice(_))).count();
    let said: Vec<String> = [
        (tasks > 0).then(|| format!("{} finished", plural(tasks, "background task"))),
        (approvals > 0).then(|| plural(approvals, "approval")),
        (blocks > 0).then(|| format!("{} blocked by auto mode", plural(blocks, "action"))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let open = crate::folds::is_open(c, Kind::Steps, c.open_steps.contains(&c.step_key(first)));
    let rows = if open { stack().prop("gap", "s").children(rows.iter().filter_map(|&at| c.session.row_at(at).and_then(|row| item_node(at, row, c, true)))) } else { stack() };
    let fold = disclosure(said.join(" · "), rows).prop("open", open).on("onOpenChange", move |_| chat::toggle_steps(first));
    let fold = if open { card().prop("variant", "raised").child(fold) } else { fold };
    fold.key(format!("notices-{}", c.row_key(first)))
}

/// An item too big to lay out, as one plain text.
fn plain(at: usize, c: &Chat) -> Node {
    let said = match c.session.row_at(at) {
        Some(Row::Reply(said) | Row::Message { said, .. } | Row::Error(said)) => truncate(said, 20_000),
        _ => "This is too long to show here.".to_owned(),
    };
    text(said).key(c.row_key(at))
}

/// A message of yours longer than this many characters shows its start, with a button for the rest.
const FOLD_CHARS: usize = 4_000;
/// How much of a long message shows folded.
const FOLDED_CHARS: usize = 1_500;
/// The app cuts a text at 20,000 characters, so a longer message is laid out as texts under it, each cut at a line break.
const PIECE_CHARS: usize = 15_000;

/// `said` in pieces of at most `max` characters, each ending at a line break (or a space) when there is one in its last
/// fifth, so nothing is lost and a break rarely falls mid-word.
fn pieces(said: &str, max: usize) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = said;
    while rest.chars().count() > max {
        let end = rest.char_indices().nth(max).map_or(rest.len(), |(at, _)| at);
        let floor = rest.char_indices().nth(max - max / 5).map_or(0, |(at, _)| at);
        let head = &rest[..end];
        let at = head.rfind('\n').or_else(|| head.rfind(' ')).filter(|at| *at >= floor).map_or(end, |at| at + 1);
        out.push(&rest[..at]);
        rest = &rest[at..];
    }
    out.push(rest);
    out
}

/// The words of a message of yours. A long one (a pasted changelog) shows its start with Show all, which lays out the whole
/// of it, in pieces the app doesn't cut.
pub(crate) fn message_text(at: usize, said: &str, c: &Chat) -> Node {
    let total = said.chars().count();
    if total <= FOLD_CHARS {
        return crate::code_words::words(&format!("said-{at}"), said, c);
    }
    let id = format!("said-{at}");
    let opened = c.open_outputs.contains(&id);
    let toggle = |label: String| {
        let id = id.clone();
        button(label, "ghost", false, move || chat::toggle_output(&id)).prop("size", "sm")
    };
    if opened {
        stack().prop("gap", "xs").children(pieces(said, PIECE_CHARS).into_iter().map(text)).child(toggle("Show less".to_owned()))
    } else {
        let end = said.char_indices().nth(FOLDED_CHARS).map_or(said.len(), |(at, _)| at);
        stack().prop("gap", "xs").child(text(format!("{}…", said[..end].trim_end()))).child(toggle(format!("Show all ({} characters)", grouped(total as u64))))
    }
}

/// Claude is waiting on you, or on a tool it started.
/// A card waits for your answer, so the status line would only repeat it.
fn asking(c: &Chat) -> bool {
    !c.session.conversation.requests.is_empty() || !c.session.ops.refusals.is_empty() || !c.session.ops.consents.is_empty() || !c.session.ops.fallbacks.is_empty()
}

/// Your message on the right, as chat apps show it, and never wider than the column less a margin on its left: a long one
/// spread over the whole width read like Claude's. `action`, the rewind and fork buttons, sits under it at the right, where
/// it never shares a row with the card.
fn bubble(card: Node, action: Option<Node>) -> Node {
    let said = row().prop("justify", "end").prop("align", "center").child(stack().prop("width", 64)).child(card);
    match action {
        Some(action) => stack().prop("gap", "xs").child(said).child(row().prop("justify", "end").child(action)),
        None => said,
    }
}

/// A row of the conversation, at `at`, or with `own` false, of a subagent's, whose messages can't be rewound.
pub(crate) fn item_node(at: usize, shown: Row, c: &Chat, own: bool) -> Option<Node> {
    let steered = own && matches!(shown, Row::Message { .. }) && c.session.steered.contains(&c.row_key(at));
    let rewind = || own.then(|| crate::bookmarks::with_button(at, c, crate::fork_view::message_actions(at, c))).flatten();
    // What a mod made of a message of yours or Claude's: its own tree in its place, or its words reworded.
    let (drawn, reworded) = if own { crate::mods_view::message(c, at, &shown) } else { (None, None) };
    let said_now = |said: &str| reworded.clone().unwrap_or_else(|| said.to_owned());
    let node = match shown {
        Row::Message { pictures: [], .. } if drawn.is_some() => bubble(card().prop("variant", "raised").maybe(drawn), rewind()),
        Row::Message { said, pictures: [] } if crate::thread_mail::reports_of(said).is_some() => crate::thread_mail::report_card(at, &crate::thread_mail::reports_of(said).unwrap_or_default(), c),
        Row::Message { said, pictures: [] } if crate::peers::reply_of(said).is_some() => {
            let (from, body) = crate::peers::reply_of(said).unwrap_or_default();
            crate::peers::reply_card(at, from, body, c)
        }
        Row::Message { said, pictures: [] } => {
            let (typed, attached) = crate::terminals::typed(said);
            let note = (!attached.is_empty()).then(|| muted(format!("Attached the output of {}", attached.join(", "))).prop("size", "small"));
            bubble(card().prop("variant", "raised").child(message_text(at, &reworded.clone().unwrap_or_else(|| typed.to_owned()), c)).maybe(note), rewind())
        }
        Row::Message { said, pictures } => {
            let card = card().prop("variant", "raised").maybe(thumbs(pictures, "Attached picture"));
            bubble(if said.is_empty() { card } else { card.child(message_text(at, said, c)) }, rewind())
        }
        Row::Pictures(pictures) => thumbs(pictures, "Picture").unwrap_or_else(stack),
        // A subagent's replies sit in its own list, which the Copy buttons' indexes don't name.
        Row::Reply(_) if own && drawn.is_some() => drawn.unwrap_or_else(stack),
        Row::Reply(said) if own => crate::status_view::reply(at, &said_now(said), c),
        // Words that name something in Wings, like an issue key, open it there.
        Row::Reply(said) => crate::edits_view::prose(said, c),
        Row::Thought(said, ms) => {
            let id = format!("thought-{}", c.row_key(at));
            let opened = crate::folds::is_open(c, Kind::Thought, c.open_outputs.contains(&id));
            thought_step(id, said, ms, opened)
        }
        Row::Report { from, name, text, note } => report_node(at, from, name, text, note, c),
        Row::Divider(said) => row().prop("justify", "center").child(muted(format!("── {said} ──")).prop("size", "small")),
        Row::Notice(said) => crate::blocked::notice(at, said, c),
        Row::Allowed(what, said) => crate::blocked::allowed_row(what, said),
        Row::Error(said) => {
            let line = crate::signin::error_line(said, at + 1 == c.session.walk().end, c);
            match crate::retry::button(at, c) {
                Some(retry) => stack().prop("gap", "s").child(line).child(retry),
                None => line,
            }
        }
        Row::Shell(tool) => step(tool, c.open_outputs.contains(&tool.id), c),
        Row::Stopped => stopped_line(at, c),
        Row::Worked(ms, spend) => {
            // The cost shows when an API key pays per token; on a subscription it is only in the hover.
            let (said, hover) = crate::spend::worked(&took(ms), &spend, c.session.meter.per_token);
            let line = muted(said).prop("size", "small");
            let line = match hover {
                Some(hover) => line.prop("title", hover),
                None => line,
            };
            // Copy, Bookmark and the time are one footer row at the foot of the turn. A turn whose work folds says how long
            // it worked on that line, over its answer.
            if own {
                let walk = c.session.walk();
                let folds = crate::status_view::answer_before(at, c).is_some_and(|answer| work_before(c, &walk, answer).is_some());
                crate::status_view::turn_footer(at, (!folds).then_some(line), c)
            } else {
                line
            }
        }
        Row::Note(title, body) => {
            let id = format!("note-{}", c.row_key(at));
            let opened = crate::folds::is_open(c, Kind::Note, c.open_outputs.contains(&id));
            note(id, title, body, opened)
        }
        Row::Job(done) => finished(at, &done, c),
        Row::Call(tool) => match &tool.detail {
            Detail::Findings(found) => crate::findings_view::card_of(tool, at, found, c),
            Detail::Shared(shared) => crate::shared_files_view::block_of(tool, shared, c),
            Detail::Browsed(_) => crate::browsing::block_of(tool, crate::browsing::is_latest(c, at), c),
            // An action alone is a card of one line.
            _ => rows_card([act_of(at, tool, c)?]),
        },
    };
    let node = if steered { steer_label(node) } else { node };
    Some(node.key(c.row_key(at)))
}

/// Lucide's `square`, the mark of a turn you stopped.
const STOP_MARK: [&str; 1] = ["M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z"];

/// Where you stopped a turn: a stop mark, "You stopped it" and, when Claude Code timed it, how long it had run. A thread's
/// turn may have been stopped by its project chat, so there it says only that it stopped.
fn stopped_line(at: usize, c: &Chat) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(lead(icon(24, 2.0, &STOP_MARK).prop("size", 12).prop("tone", "muted")))
        .child(muted(if c.thread.is_some() { "Stopped" } else { "You stopped it" }))
        .maybe(c.session.stopped_after(at).map(|ms| muted(format!("· after {}", took(ms))).prop("size", "small")))
}

/// Over a message of yours read while the turn ran: "Steer", as it steered that turn rather than waiting for the next.
fn steer_label(node: Node) -> Node {
    let label = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .prop("title", "Sent while the turn ran: read at its next step")
        .child(icon(24, 2.0, &icons::CORNER_DOWN_RIGHT).prop("size", 12).prop("tone", "muted"))
        .child(muted("Steer").prop("size", "small"));
    stack().prop("gap", "xs").child(row().prop("justify", "end").child(label)).child(node)
}

/// A run of tool calls as one line that says what they did, open only when you open it (or, in Detailed, until you shut
/// it): one that opened while a call ran and shut once it ended showed the calls for a moment and hid them again. The
/// line under the conversation says what runs. Closed, its calls aren't built at all.
#[cfg(test)]
pub(crate) fn steps(first: usize, tools: &[&Tool], c: &Chat) -> Node {
    let parts: Vec<RunPart> = tools.iter().map(|tool| RunPart::Call(tool)).collect();
    run(first, &parts, c)
}

/// What a run holds, in order: its calls, and the thoughts between them (`joins`).
pub(crate) enum RunPart<'a> {
    Call(&'a Tool),
    Thought(usize, &'a str, u64),
}

/// A run of tool calls and the thoughts between them as one line, "Ran 2 commands · thought for 12s"; opened, each call
/// and thought in order.
fn run(first: usize, parts: &[RunPart], c: &Chat) -> Node {
    let tools: Vec<&Tool> = parts.iter().filter_map(|part| if let RunPart::Call(tool) = part { Some(*tool) } else { None }).collect();
    let tools = tools.as_slice();
    let open = run_open(c, first, parts.iter().any(|part| matches!(part, RunPart::Thought(..))));
    let failed = tools.iter().filter(|tool| matches!(tool.output, Some((_, true)))).count();
    let mut said = describe(tools, &c.session);
    if failed > 0 {
        said.push_str(&format!(" · {failed} failed"));
    }
    let cut = tools.iter().filter(|tool| c.session.was_interrupted(tool)).count();
    if cut > 0 {
        said.push_str(&format!(" · {cut} interrupted"));
    }
    let thought_ms: u64 = parts.iter().map(|part| if let RunPart::Thought(_, _, ms) = part { *ms } else { 0 }).sum();
    if thought_ms >= 1000 {
        said.push_str(&format!(" · thought for {}", took(thought_ms)));
    }
    // With `outputs_open` each call's output shows unless its kind starts shut or you shut it, else only what you opened.
    let calls = |outputs_open: bool| {
        stack().prop("gap", "s").children(parts.iter().map(|part| match part {
            RunPart::Call(tool) => {
                let opened = prefs::is_open(outputs_open && c.opens.get(Kind::of_tool(&tool.name)), c.open_outputs.contains(&tool.id));
                crate::search::mark_call(c, &tool.id, step(tool, opened, c))
            }
            RunPart::Thought(at, said, ms) => {
                let id = format!("thought-{}", c.row_key(*at));
                let opened = crate::folds::is_open(c, Kind::Thought, c.open_outputs.contains(&id));
                thought_step(id, said, *ms, opened)
            }
        }))
    };
    let rows = if open {
        let rows = calls(c.detailed);
        // Every output of a long run, even folded to its first lines, would take most of the page's nodes and push the rest
        // of the conversation out: its calls then show as lines, with the outputs for you to open.
        if c.detailed && rows.count() > BUDGET / 2 { calls(false) } else { rows }
    } else {
        stack().prop("gap", "s")
    };
    // A mod may draw the count line in place of the chat's.
    let fold = match crate::mods_view::group(c, first, tools) {
        Some(drawn) => Node::new("Disclosure")
            .child(Node::new("Slot").prop("name", "summary").child(drawn))
            .child(Node::new("Slot").prop("name", "body").child(rows))
            .prop("open", open)
            .on("onOpenChange", move |_| chat::toggle_steps(first)),
        None => {
            // The board's summary row: a check in a circle (green once it is done), what the calls did, how long they took, and a
            // chevron at the end. The row is what opens and shuts the calls under it.
            let running = tools.iter().any(|tool| c.session.runs(tool));
            let ran: u64 = tools.iter().filter_map(|tool| c.session.ran_for(&tool.id)).sum::<u64>() + thought_ms;
            let mark = if running {
                spinner()
            } else {
                icon(24, 2.0, &crate::pane::TASKS).prop("size", 16).prop("tone", if failed > 0 || cut > 0 { "danger" } else { "success" })
            };
            let head = row()
                .prop("gap", "s")
                .prop("align", "center")
                .prop("grow", true)
                .child(lead(mark))
                .child(text(said.as_str()).prop("tone", "muted").prop("truncate", true))
                .maybe((!running && ran >= 1000).then(|| muted(format!("· {}", took(ran))).prop("size", "small")))
                .child(icon(24, 2.0, if open { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 14).prop("tone", "muted"));
            let head = list_button([head], move || chat::toggle_steps(first)).prop("title", if open { "Hide the steps" } else { "Show the steps" });
            stack().prop("gap", "xs").child(head).child(rows)
        }
    };
    // Opened, the run's calls are one raised card.
    let fold = if open { card().prop("variant", "raised").child(fold) } else { fold };
    // A shut run shows the pictures its reads gave back under its line when File reads is on, in call order: opened, each
    // shows under its own call instead.
    let pictures: Vec<String> = tools.iter().filter(|tool| tool.name == "Read" && c.opens.get(Kind::Read)).flat_map(|tool| tool.images.iter().cloned()).collect();
    match thumbs(&pictures, "Picture from a file read") {
        Some(pictures) => stack().prop("gap", "xs").child(fold).maybe((!open).then(|| under(FOLD_MARK, pictures))).key(format!("steps-{}", c.row_key(first))),
        None => fold.key(format!("steps-{}", c.row_key(first))),
    }
}

/// How wide the mark before a call's name is, and the chevron before a run's line.
const CALL_MARK: u32 = 16;
const FOLD_MARK: u32 = 11;

/// `node` under a line's words, not under its mark: past the line's inset, the `mark` and the gap after it.
fn under(mark: u32, node: Node) -> Node {
    inset(row().prop("gap", "s").prop("grow", true).child(stack().prop("width", mark)).child(node.prop("grow", true)))
}

/// What a run of tool calls did, by kind: "Ran 2 commands · Read 3 files".
fn describe(tools: &[&Tool], session: &Session) -> String {
    let kinds: [(&[&str], &str, &str); 8] = [
        (&["Bash"], "Ran", "command"),
        (&["Read"], "Read", "file"),
        (&["Edit", "MultiEdit", "Write", "NotebookEdit"], "Edited", "file"),
        (&["Grep", "Glob"], "Searched", "time"),
        (&["WebFetch", "WebSearch"], "Looked up", "page"),
        (&["Task", "Agent"], "Ran", "subagent"),
        (&["Skill"], "Loaded", "skill"),
        (&["TodoWrite", "TaskCreate", "TaskUpdate"], "Updated the checklist", ""),
    ];
    let known = |tool: &&&Tool| kinds.iter().any(|(names, ..)| names.contains(&tool.name.as_str()));
    let mut parts: Vec<String> = kinds
        .iter()
        .filter_map(|(names, verb, noun)| {
            let n = tools.iter().filter(|tool| names.contains(&tool.name.as_str())).count();
            // The checklist shows above the message box: how often it changed says nothing.
            // A call that has no result yet still runs: "Running 2 commands" when all do, "2 commands · 1 running" (the total
            // first, then how many of them run) when some are done, so the count never says ran for one that still runs.
            let running = if *verb == "Ran" { tools.iter().filter(|tool| names.contains(&tool.name.as_str()) && session.runs(tool)).count() } else { 0 };
            (n > 0).then(|| match (noun.is_empty(), running) {
                (true, _) => (*verb).to_owned(),
                (false, 0) => format!("{verb} {}", plural(n, noun)),
                (false, all) if all == n => format!("Running {}", plural(n, noun)),
                (false, some) => format!("{} · {some} running", plural(n, noun)),
            })
        })
        .collect();
    let others = tools.iter().filter(|tool| !known(tool)).count();
    if others > 0 {
        parts.push(format!("Used {}", plural(others, "tool")));
    }
    parts.join(" · ")
}

/// One tool call: what it is, and what it did or printed, folded. The fold is built only once you open it.
fn step(tool: &Tool, opened: bool, c: &Chat) -> Node {
    let output = tool.output.as_ref().map(|(output, failed)| (output.as_str(), *failed)).filter(|(output, _)| !output.trim().is_empty());
    let mark = match &tool.output {
        None if c.session.was_interrupted(tool) => lead(text("–").prop("tone", "muted")).prop("title", "Stopped when Claude Code restarted"),
        None => lead(spinner()),
        // The mark of a failure is in the same 16 point box as the others, so the names line up; its pill follows the name.
        Some((_, true)) => lead(text("✗").prop("tone", "danger")),
        Some(_) => lead(text("✓").prop("tone", "success")),
    };
    let failure = tool.output.as_ref().filter(|(_, failed)| *failed).map(|(output, _)| badge(exit_code(output).map_or("Failed".to_owned(), |code| format!("Failed · exit {code}")), Some("danger")));
    // A subagent's description is a sentence, not a command or a path: plain text.
    let subagent = crate::session::is_subagent_tool(&tool.name);
    let shell = tool.name == "Shell";
    // The kinds Claude does most (searches, reads, edits, test runs...) get the board's row: icon, verb, target, a small picture
    // of the result, and the time. Written from the call's own input and result, so it never changes once the call has ended.
    let looked = crate::tool_pictures::look(tool, &c.cwd);
    let head = if let Some(look) = &looked {
        call_head(tool, look, opened, c)
    } else {
    row()
        .prop("gap", "s")
        .prop("align", "baseline")
        .child(mark)
        .maybe((!shell).then(|| text(tool.name.as_str()).prop("weight", "medium")))
        .maybe(failure)
        .child(
            text(tool.summary.as_str())
                .prop("mono", !subagent)
                .prop("size", "small")
                .prop("tone", "muted")
                .prop("truncate", true)
                .prop("grow", true)
                // The line is cut at its first break and its width: the hover has all of it.
                .prop("title", if tool.input.whole.is_empty() { tool.summary.as_str() } else { tool.input.whole.as_str() }),
        )
        .children(facts(tool))
        .maybe(call_note(tool, c))
        .maybe(open_subagent(tool, c))
        .maybe(open_terminal(tool))
        .maybe(crate::plan_doc_view::step_link(c, tool))
        .maybe(crate::actions_view::background_button(tool, c))
    };
    // A mod that draws the call's row draws it here instead, and its result under it.
    let head = crate::mods_view::tool_head(c, tool, head);
    let mod_result = crate::mods_view::tool_result(c, tool);
    // A failed call shows the end of its error under its line, closed or not: that is what you open it for.
    let error = output.filter(|(_, failed)| *failed && !opened && looked.is_none()).map(|(said, _)| {
        let lines: Vec<&str> = said.trim_end().lines().collect();
        let tail = lines[lines.len().saturating_sub(4)..].join("\n");
        under(CALL_MARK, text(truncate(&tail, 600)).prop("mono", true).prop("size", "small").prop("tone", "danger"))
    });
    // What it gave back as pictures (a Read of an image, a screenshot) shows under its line, closed or not. A file read
    // is the file: Verbose leaves its picture out with its text when File reads is off, unless you opened it.
    let pictures = thumbs(&tool.images, "Picture from the tool").filter(|_| opened || !c.detailed || tool.name != "Read").map(|pictures| under(CALL_MARK, pictures));
    let row_id = tool.id.clone();
    // Opened, the whole call under its line: its input whole, then what it printed. In the same inset as the error's tail.
    let whole = opened.then(|| {
        let picture = looked.as_ref().filter(|look| shows_picture(look)).map(|look| stack().prop("gap", "s").children(crate::tool_pictures::card_body(look, tool)).key("picture"));
        under(CALL_MARK, stack().prop("gap", "s").maybe(picture).child(body(tool, output, c.session.ran_for(&tool.id), crate::diff_view::look(c))))
    });
    // The call's line is what opens and shuts it, as a row of a list does.
    let head = list_button([head.prop("grow", true)], move || chat::toggle_output(&row_id));
    stack().prop("gap", "xs").child(head).maybe(mod_result).maybe(error).maybe(pictures).maybe(whole)
    .key(tool.id.as_str())
}

/// Whether an opened call shows the parsed picture over its text: where the picture says more than the diff or the file does.
fn shows_picture(look: &crate::tool_pictures::Look) -> bool {
    use crate::tool_pictures::{Kind, Outcome};
    !matches!(look.kind, Kind::Edit | Kind::Write | Kind::Read | Kind::Other | Kind::Mcp | Kind::Browser) && !matches!(look.outcome, Outcome::Failed(_) | Outcome::Pending | Outcome::Done)
}

/// The board's row for a call: its icon (a spinner while it runs), its verb, its target, a small picture of the result, what
/// the result says, the time it took and a chevron. A failed call keeps its place and says why in danger.
fn call_head(tool: &Tool, look: &crate::tool_pictures::Look, opened: bool, c: &Chat) -> Node {
    use crate::tool_pictures as pictures;
    let running = c.session.runs(tool);
    let mark = if running {
        lead(spinner())
    } else if c.session.was_interrupted(tool) {
        lead(text("–").prop("tone", "muted")).prop("title", "Stopped when Claude Code restarted")
    } else {
        lead(icon(24, 2.0, look.icon()).prop("size", 14).prop("tone", if look.bad() { "danger" } else { "muted" }))
    };
    let (said, tone) = pictures::said(look);
    let whole = if tool.input.whole.is_empty() { look.target.as_str() } else { tool.input.whole.as_str() };
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(mark)
        .child(text(if running { look.name.as_str() } else { look.past.as_str() }).prop("weight", "medium"))
        .child(text(look.target.as_str()).prop("mono", look.code_target()).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("grow", true).prop("title", whole))
        .maybe(pictures::row_picture(look))
        .maybe((!said.is_empty()).then(|| text(said).prop("size", "small").prop("tone", tone).prop("truncate", true)))
        .maybe(c.session.ran_for(&tool.id).map(|ms| muted(ran_for(ms)).prop("size", "small")))
        .maybe(open_subagent(tool, c))
        .maybe(open_terminal(tool))
        .child(icon(24, 2.0, if opened { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 12).prop("tone", "muted"))
}

/// A subagent's call opens its conversation in the sidebar, once Claude Code has said its id.
fn open_subagent(tool: &Tool, c: &Chat) -> Option<Node> {
    if !crate::session::is_subagent_tool(&tool.name) || !crate::subagent_relay::can_open(c, &tool.id) {
        return None;
    }
    let id = tool.id.clone();
    Some(button("Open", "ghost", false, move || crate::tasks_view::open_subagent(&id)).prop("size", "sm").prop("title", "Its conversation, in the sidebar"))
}

/// A call that opened, messaged or read a terminal has an Open that shows it. A terminal Wings no longer lists is closed:
/// its button waits and says so.
fn open_terminal(tool: &Tool) -> Option<Node> {
    let pane = crate::terminals::target(tool)?;
    let open = crate::terminals::is_open(&pane);
    let title = if open { "Show that terminal" } else { "That terminal is closed" };
    Some(button("Open", "ghost", false, move || crate::terminals::focus(&pane)).prop("size", "sm").prop("disabled", !open).prop("title", title).key("open-terminal"))
}

/// What a call's line would leave out: that an MCP server served a skill, and whether a notification went to your phone.
fn call_note(tool: &Tool, c: &Chat) -> Option<Node> {
    if tool.name == "Skill" && c.session.mcp_skills.contains(&tool.id) {
        return Some(badge("MCP", None).prop("title", "An MCP server served this skill"));
    }
    let (said, _) = tool.output.as_ref().filter(|_| tool.name == "PushNotification")?;
    let note = if said.contains("Mobile push requested") {
        "Push requested"
    } else if said.contains("Remote Control inactive") {
        "Not pushed: Remote Control is off"
    } else if said.contains("disabled in /config") {
        "Not pushed: turned off in /config"
    } else {
        return None;
    };
    Some(text(note).prop("size", "small").prop("tone", "muted").prop("title", said.as_str()))
}

/// A small mono text on a call's head line.
fn fact(said: impl Into<String>, tone: &str) -> Node {
    text(said).prop("mono", true).prop("size", "small").prop("tone", tone)
}

/// What a call's head line says after its summary: the lines an edit changes, the lines written, which lines were read,
/// how many files a search found.
fn facts(tool: &Tool) -> Vec<Node> {
    match &tool.detail {
        Detail::Diff(Diff { added, removed, .. }) => vec![fact(format!("+{added}"), "success"), fact(format!("−{removed}"), "danger")],
        Detail::Write { lines, .. } => vec![fact(format!("+{}", plural(*lines, "line")), "success")],
        Detail::Read(Some(range)) => vec![fact(range.as_str(), "muted")],
        Detail::Search => {
            let found = tool.output.as_ref().and_then(|(output, _)| files_found(&tool.name, output));
            found.map(|n| fact(plural(n, "file"), "muted")).into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// What a call's fold holds: the diff, the start of the file, its input whole where its line cuts it, and what it printed. A long block
/// shows its first lines with a row that opens the rest (`code_view.rs`), in the file's language where the call names a file.
fn body(tool: &Tool, output: Option<(&str, bool)>, ran: Option<u64>, look: crate::diff_view::Look) -> Node {
    let failed = output.is_some_and(|(_, failed)| failed);
    let language = code_view::language_of_path(&tool.summary);
    let mut body = stack().prop("gap", "s");
    match &tool.detail {
        Detail::Diff(diff) if !failed => body = body.child(crate::diff_view::finished(&format!("diff-{}", tool.id), language, diff, look)),
        Detail::Write { lines, head } if !failed => {
            let key = format!("write-{}", tool.id);
            body = body.child(code_view::block(&key, &head.join("\n"), language));
            if *lines > head.len() && (code_view::is_open(&key) || head.len() <= code_view::FOLD_LINES) {
                body = body.child(muted(format!("{} more", plural(lines - head.len(), "line"))));
            }
        }
        Detail::Command(command) if command.contains('\n') || !tool.input.whole.is_empty() => body = body.child(code_view::block(&format!("cmd-{}", tool.id), command, "sh")),
        // The field its line is cut from, whole.
        _ if !tool.input.whole.is_empty() => body = body.child(code_view::block(&format!("in-{}", tool.id), &tool.input.whole, "")),
        // A call whose input fits its line: the line itself, whole.
        Detail::Plain | Detail::Search | Detail::Command(_) if tool.input.fields.is_empty() && !tool.summary.is_empty() => body = body.child(code_view::block(&format!("in-{}", tool.id), &tool.summary, "")),
        _ => {}
    }
    // The rest of what it was given, one field a line.
    for (name, value) in &tool.input.fields {
        let field = row().prop("gap", "s").prop("align", "baseline").child(muted(name.as_str()).prop("size", "small")).child(text(value.as_str()).prop("size", "small").prop("mono", true).prop("grow", true));
        body = body.child(field.key(format!("field-{name}")));
    }
    // How long it ran, in the same line style as the fields above it; unknown, it says nothing.
    if let Some(ms) = ran {
        let field = row().prop("gap", "s").prop("align", "baseline").child(muted("ran").prop("size", "small")).child(text(ran_for(ms)).prop("size", "small").prop("mono", true).prop("grow", true));
        body = body.child(field.key("field-ran"));
    }
    match output {
        Some((output, _)) if failed || !matches!(tool.detail, Detail::Diff(_) | Detail::Write { .. }) => {
            let key = format!("out-{}", tool.id);
            // A file read is the file: its language comes from its name. What a command or a search printed stays plain.
            match (&tool.detail, failed) {
                (Detail::Read(_), false) => body.child(code_view::block(&key, &code_view::unnumbered(output), language)),
                // What a command printed ends with how it went: it folds to its last lines.
                _ if matches!(tool.name.as_str(), "Bash" | "Shell") => body.child(code_view::tail_block(&key, output, "")),
                _ => body.child(code_view::block(&key, output, "")),
            }
        }
        _ => body,
    }
}

/// The most checklist lines shown at once.
const TODOS_SHOWN: usize = 12;

/// Claude's checklist, a raised card at the top of the message box's own column, so it keeps the gap the queue card and the
/// box have between them: how many are done, folded to that line when you fold it.
fn todo_card(c: &Chat) -> Option<Node> {
    let todos = &c.session.conversation.tasks;
    if todos.is_empty() {
        return None;
    }
    let done = todos.iter().filter(|todo| todo.status == TaskStatus::Done).count();
    let folded = c.todos_folded;
    let working = c.session.working;
    let active = todos.iter().find(|todo| todo.status == TaskStatus::Running);
    // Its count on the left, what is under way beside it once folded, and Hide or Show on the right.
    let mut head = row().prop("gap", "s").prop("align", "center").child(text(format!("{done} of {} done", todos.len())).prop("weight", "medium"));
    let doing = active.filter(|_| folded).map(|todo| text(running_words(todo)).prop("tone", "muted").prop("size", "small").prop("truncate", true).prop("shimmer", working));
    head = head.child(stack().prop("grow", true).maybe(doing));
    head = head.child(button(if folded { "Show" } else { "Hide" }, "ghost", false, chat::toggle_todos).prop("size", "sm"));
    let mut list = card().prop("variant", "raised").child(head);
    if !folded {
        // A long list shows what is left first; the header still counts what is done.
        let shown: Vec<&wire::Task> = if todos.len() > TODOS_SHOWN { todos.iter().filter(|todo| todo.status != TaskStatus::Done).collect() } else { todos.iter().collect() };
        let rows = shown.iter().take(TODOS_SHOWN).map(|todo| todo_line(todo, working));
        let more = (shown.len() > TODOS_SHOWN).then(|| muted(format!("{} more", plural(shown.len() - TODOS_SHOWN, "item"))));
        list = list.child(stack().prop("gap", "none").children(rows).maybe(more));
    }
    Some(list.key("todos"))
}

/// One checklist line: done is muted with a check, the one in progress shimmers while Claude works.
pub(crate) fn todo_line(todo: &wire::Task, working: bool) -> Node {
    let line = row().prop("gap", "s").prop("align", "baseline").key(todo.id.as_str());
    match todo.status {
        TaskStatus::Done => line.child(text("✓").prop("tone", "success").prop("size", "small")).child(muted(todo.text.as_str()).prop("size", "small")),
        TaskStatus::Running => line.child(text("●").prop("tone", "info").prop("size", "small")).child(text(running_words(todo)).prop("size", "small").prop("weight", "medium").prop("shimmer", working)),
        TaskStatus::Pending => line.child(muted("○").prop("size", "small")).child(text(todo.text.as_str()).prop("size", "small")),
        // Claude Code drops a task rather than cancel it; another agent's cancelled one is muted, with a cross.
        TaskStatus::Cancelled => line.child(muted("✕").prop("size", "small")).child(muted(todo.text.as_str()).prop("size", "small")),
    }
}

/// What a checklist line reads as while it runs: its own wording for that, else its text.
fn running_words(todo: &wire::Task) -> &str {
    todo.active.as_deref().unwrap_or(&todo.text)
}

/// What Claude thought, as a call's row among the calls around it: a bulb, "Thought", its first line, how long it took and a
/// chevron. The row opens it, and all of it shows under the line, where a call's output does, with the line's own words
/// gone from it then. `id` names it among the open outputs, and as a node.
fn thought_step(id: String, said: &str, ms: u64, opened: bool) -> Node {
    let first = if opened { "" } else { said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default() };
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("grow", true)
        .child(lead(icon(24, 2.0, &LIGHTBULB).prop("size", 14).prop("tone", "muted")))
        .child(text("Thought").prop("weight", "medium"))
        .child(text(first).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("grow", true))
        .maybe((ms >= 1000).then(|| muted(took(ms)).prop("size", "small")))
        .child(icon(24, 2.0, if opened { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT }).prop("size", 12).prop("tone", "muted"));
    let whole = opened.then(|| under(CALL_MARK, text(said).prop("tone", "muted").prop("size", "small")));
    let key = id.clone();
    stack().prop("gap", "xs").child(list_button([head], move || chat::toggle_output(&key)).prop("title", if opened { "Hide the thought" } else { "Show the thought" })).maybe(whole).key(id)
}

/// What Claude Code wrote in your name, as a quiet line on the left you can open, apart from your own messages.
/// `id` names it among the open outputs.
fn note(id: String, title: &str, body: &str, opened: bool) -> Node {
    let text_ = if opened { text(body).prop("tone", "muted").prop("size", "small") } else { stack() };
    let fold = disclosure(format!("⚙ {title}"), text_).prop("open", opened).on("onOpenChange", move |_| chat::toggle_output(&id));
    row().child(fold)
}

/// The line where a background agent, command or monitor ended: a mark, what ended and how long it ran, an Open button
/// while Claude Code still has the agent or the command's output, and what it reported folded under it.
fn finished(at: usize, done: &Finished, c: &Chat) -> Node {
    let mark = match done.status.as_str() {
        "failed" => text("✗").prop("tone", "danger"),
        "stopped" | "killed" => muted("■"),
        _ => text("✓").prop("tone", "success"),
    };
    let tone = if done.failed() { "danger" } else { "muted" };
    // A command's description can be the whole command, many lines long: the line is cut at its first break and its
    // width, as a call's line is, and the hover has all of it.
    let title = text(done.title()).prop("size", "small").prop("tone", tone).prop("truncate", true).prop("grow", true).prop("title", done.title());
    // Under a second, a time says nothing.
    let time = done.took.filter(|ms| *ms >= 1000).map(|ms| text(took(ms)).prop("size", "small").prop("tone", tone));
    let open = if done.kind == "Agent" {
        let id = done.call.clone();
        (!id.is_empty() && c.session.subagents.contains_key(&id)).then(|| button("Open", "outline", false, move || crate::tasks_view::open_subagent(&id)).prop("title", "Its transcript"))
    } else {
        let id = done.task.clone();
        c.session.tasks.iter().any(|task| task.id == id && task.has_output()).then(|| button("Open", "outline", false, move || chat::open_task(&id)).prop("title", "What it printed"))
    };
    let line = row().prop("gap", "s").prop("align", "center").child(mark).child(title).maybe(time).maybe(open.map(|open| open.prop("size", "sm")));
    let opened = crate::folds::is_open(c, Kind::Summary, c.open_outputs.contains(&format!("finished-{at}")));
    let id = format!("finished-{at}");
    let body = if opened { text(done.report.as_str()).prop("tone", "muted").prop("size", "small") } else { stack() };
    stack()
        .prop("gap", "xs")
        .child(line)
        .maybe((!done.report.is_empty()).then(|| row().child(disclosure("Summary", body).prop("open", opened).on("onOpenChange", move |_| chat::toggle_output(&id)))))
}

/// A subagent's report to this chat: who it is from with an Open button for its tab, Claude Code's warning above it when
/// it flagged one (never folded), and the report as a reply, whole. With the setting on, it starts as its first line.
fn report_node(at: usize, from: &str, name: &str, said: &str, note: Option<&str>, c: &Chat) -> Node {
    let id = if from.is_empty() { String::new() } else { c.session.agents.call_of(from).unwrap_or(from).to_owned() };
    let target = crate::subagents::target(&c.session, &id);
    let who = target.map(|(_, title)| title).filter(|title| !title.is_empty()).or_else(|| Some(name.to_owned()).filter(|name| !name.is_empty())).unwrap_or_else(|| "a subagent".to_owned());
    let open = crate::subagent_relay::can_open(c, &id).then(|| button("Open", "outline", false, move || crate::tasks_view::open_subagent(&id)).prop("title", "Its transcript").prop("size", "sm"));
    let head = row().prop("gap", "s").prop("align", "center").child(text("↩").prop("tone", "muted")).child(text(format!("Report from {who}")).prop("weight", "medium").prop("size", "small")).maybe(open);
    let key = format!("report-{at}");
    let opened = prefs::is_open(!c.fold_reports, c.open_outputs.contains(&key));
    let first = said.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or_default();
    let (summary, body) = if opened { ("Report".to_owned(), crate::status_view::reply(at, said, c)) } else { (truncate(first, 160), stack()) };
    let fold = row().child(disclosure(summary, body).prop("open", opened).on("onOpenChange", move |_| chat::toggle_output(&key)));
    stack().prop("gap", "xs").maybe(note.map(|note| notice("warn", note))).child(head).child(fold)
}

/// The card for a question of Claude's, as the conversation has the request open: a tool to allow, questions to answer,
/// or a plan to approve. None once it is closed.
pub(crate) fn ask_node(ask: &Ask, c: &Chat) -> Option<Node> {
    let request = c.session.conversation.requests.iter().find(|open| open.id == ask.request)?;
    let none = Draft::default();
    let draft = c.drafts.get(&request.id).unwrap_or(&none);
    let agent = crate::link::agent_name(c.provider.as_deref());
    Some(match request.kind {
        // What mods add to the dialog shows above it.
        wire::RequestKind::Question => match crate::mods_view::question(c, &request.id) {
            Some(added) => stack().prop("gap", "s").child(added).child(questions_node(request, draft, &agent)),
            None => questions_node(request, draft, &agent),
        },
        wire::RequestKind::Plan => plan_node(request, draft, c),
        _ => permission_node(request, ask, draft, c),
    })
}

/// The request's option that does `effect`, if it offers one.
fn option_of(request: &wire::Request, effect: wire::Effect) -> Option<&wire::RequestOption> {
    request.options.iter().find(|option| option.effect == effect)
}

/// A title with the paths under the chat's folder read from it, as the chat shows paths.
fn from_folder(title: &str, cwd: &str) -> String {
    title.replace(&format!(" {}/", cwd.trim_end_matches('/')), " ")
}

/// The text field for what Claude should hear along with a no.
fn feedback_field(request: &str, draft: &Draft, label: &str, placeholder: &str) -> Node {
    let request = request.to_owned();
    text_input(label, draft.feedback.as_str(), move |said| chat::edit(&request, |draft| draft.feedback = said)).prop("placeholder", placeholder)
}

/// The longest detail a card draws as text: the rest is drawn as code.
const LONG_DETAIL: usize = 16_000;

/// The key that clicks Always allow on a permission card, where Claude Code offers it: the one its VS Code extension
/// uses. Needs Wings 0.2.153; an older Wings drops the key and keeps the button.
const ALWAYS_ALLOW_KEYS: &str = "cmd-shift-enter";

/// The proposed text as a field to change. Enter adds a line, so only the buttons allow.
fn edit_field(id: &str, edit: &wire::EditField, value: &str) -> Node {
    let request = id.to_owned();
    Node::new("Textarea")
        .prop("label", edit.label.as_str())
        .prop("variant", "bare")
        .prop("rows", edit.lines)
        .prop("autoFocus", true)
        .prop("value", value)
        .on("onChange", move |event| {
            let said = event["value"].as_str().unwrap_or_default().to_owned();
            chat::edit_proposal_text(&request, said);
            wings_plugin::ui::unchanged();
        })
        .key(format!("edit-{id}"))
}

/// A tool call to allow, from the request: its title, why it asks, what it does, and its options by what they do. The diff
/// of an edit against the file on disk is the chat's own reading (`ask.preview`).
fn permission_node(request: &wire::Request, ask: &Ask, draft: &Draft, c: &Chat) -> Node {
    let (deny, once, always) = (request.id.clone(), request.id.clone(), request.id.clone());
    // A reason the agent marks as a warning stands out; any other is a quiet line.
    let mut body: Vec<Node> = request.reason.iter().map(|why| if request.caution { notice("warn", why.as_str()) } else { muted(why.as_str()) }).collect();
    // An edit or a write that was read against its file shows as a diff, with the lines round it.
    let diff = crate::diff_view::ask_diff(ask);
    let editing = draft.edit.as_deref().filter(|_| request.edit.is_some());
    // What is past the most the chat keeps is cut, and then can't be allowed here.
    let whole = request.detail.as_deref().unwrap_or_default();
    let cut_short = whole.len() > crate::session::ASK_KEPT;
    let detail = if cut_short { std::borrow::Cow::Owned(crate::session::cut(whole, crate::session::ASK_KEPT)) } else { std::borrow::Cow::Borrowed(whole) };
    match diff {
        // While you edit, the field holds the proposed text, and the diff of Claude's version waits above it.
        _ if editing.is_some() => {
            if let Some(preview) = diff {
                body.push(wings_plugin::ui::text(crate::session::ask_head(&ask.tool, &ask.input)).prop("mono", true).prop("size", "small"));
                let _ = preview;
            }
            if let Some(edit) = &request.edit {
                body.push(edit_field(&request.id, edit, editing.unwrap_or_default()));
            }
        }
        Some(preview) => body.extend(crate::diff_view::ask_body(ask, preview, crate::diff_view::look(c))),
        // Past what a line of text reads well, the detail is one `Code` node, which holds far more than a text.
        None if detail.len() > LONG_DETAIL => body.push(wings_plugin::markdown::highlighted_code(&detail, "")),
        None => body.push(text(&*detail).prop("mono", true).prop("size", "small")),
    }
    // A diff holds the whole change, so an ask whose text was cut is still one to allow when it shows as one.
    let cut_short = cut_short && diff.is_none();
    if cut_short {
        body.push(text("This is too long to show here in full, so it can't be allowed here. Open the session in the terminal to read it.").prop("tone", "warn"));
    }
    if request.feedback {
        body.push(feedback_field(&request.id, draft, "Reason for denying", &format!("Why not, or what to do instead ({} reads it)", crate::link::agent_name(c.provider.as_deref()))));
    }
    // The board's card: an amber dot and the title, the body, then "Don't allow" and "Allow" at the right, with what else a
    // person can pick (Always allow, Edit) in a menu on the chevron beside Allow.
    let more: Vec<Node> = [
        option_of(request, wire::Effect::AllowAlways).map(|option| menu_item(&option.label, move || chat::allow(&always, true)).prop("disabled", cut_short).shortcut(ALWAYS_ALLOW_KEYS)),
        request.edit.as_ref().map(|_| {
            let id = request.id.clone();
            let on = editing.is_some();
            menu_item(if on { "Cancel edit" } else { "Edit" }, move || chat::edit_proposal(&id, !on))
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    let label = |effect, or: &'static str| option_of(request, effect).map_or(or, |option| option.label.as_str());
    let allow = button(label(wire::Effect::AllowOnce, "Allow"), "default", false, move || chat::allow(&once, false)).prop("disabled", cut_short).key("allow");
    // With a menu, Allow and its chevron are one split button, as on the board.
    let allow: Node = if more.is_empty() {
        allow
    } else {
        let chevron = Node::new("Button")
            .prop("variant", "default")
            .prop("size", "icon")
            .prop("join", "end")
            .prop("label", "More ways to allow")
            .prop("title", "More ways to allow")
            .child(icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 14));
        row().prop("gap", "none").prop("align", "center").child(allow.prop("join", "start")).child(wings_plugin::ui::menu(chevron, more, true).key("allow-more"))
    };
    let actions = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .prop("justify", "end")
        .prop("grow", true)
        .child(button(label(wire::Effect::Deny, "Don't allow"), "ghost", false, move || chat::deny(&deny)).key("deny"))
        .child(allow);
    let asked = request.at.unwrap_or(0);
    let title = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("grow", true)
        .child(Node::new("Dot").prop("tone", "warn"))
        .child(text(from_folder(&request.title, &c.cwd)).prop("weight", "strong").prop("grow", true))
        .children((asked > 0).then(|| muted("Waiting").prop("size", "small").prop("since", asked)));
    // A permission prompt's edge is the warning colour.
    Node::new("Confirm")
        .prop("tone", "warn")
        .child(Node::new("Slot").prop("name", "title").child(title))
        .child(Node::new("Slot").prop("name", "body").children(body))
        .child(Node::new("Slot").prop("name", "actions").child(actions))
}

/// Lucide's `circle` and `square` outlines (the same 18-point size in a 24-point box), with the dot a picked round mark
/// holds and the tick a picked box holds.
const RING: &str = "M12 3a9 9 0 1 0 0 18a9 9 0 1 0 0-18z";
const BOX: &str = "M5 3h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z";
const DOT: &str = "M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z";
const TICK: &str = "m9 12 2 2 4-4";

/// The mark before an option: a ring for one answer and a box for several, the same size, filled in when picked.
fn choice_mark(multi: bool, picked: bool) -> Node {
    let shapes: Vec<&str> = match (multi, picked) {
        (false, false) => vec![RING],
        (false, true) => vec![RING, DOT],
        (true, false) => vec![BOX],
        (true, true) => vec![BOX, TICK],
    };
    icon(24, 2.0, &shapes).prop("size", 16).prop("tone", if picked { "info" } else { "muted" })
}

/// The questions with their options, and a field for another answer each. Several are asked one at a time, as Claude
/// Code's own menu does: Next once one is answered, and picking the one answer of a question moves on.
fn questions_node(request: &wire::Request, draft: &Draft, agent: &str) -> Node {
    let questions = &request.questions;
    let count = questions.len();
    let step = draft.step.min(count.saturating_sub(1));
    let last = step + 1 >= count;
    let mut body = Vec::new();
    for (q, question) in questions.iter().enumerate().filter(|(q, _)| count < 2 || *q == step) {
        let multi = question.multiple;
        let options = question.options.as_slice();
        // One row an option, as Claude Code's own menu lists them: a mark, the label, and the whole description under it
        // in muted text, so every row's words start at one x. A round mark is one answer, a box is several.
        let advance = count > 1 && !multi && !last;
        let mut rows: Vec<Node> = options
            .iter()
            .enumerate()
            .map(|(o, option)| {
                let request = request.id.clone();
                let words = stack()
                    .prop("gap", "xs")
                    .prop("grow", true)
                    .child(crate::code_words::inline(&option.label).prop("weight", "medium"))
                    .maybe(option.description.as_deref().filter(|said| !said.is_empty()).map(|said| crate::code_words::inline(said).prop("tone", "muted").prop("size", "small")));
                let line = row().prop("gap", "m").prop("align", "start").child(choice_mark(multi, draft.is_picked(q, o))).child(words);
                list_button([line], move || {
                    chat::edit(&request, |draft| {
                        draft.toggle(q, o, multi);
                        if advance && draft.has_answer(q) {
                            draft.step = q + 1;
                        }
                    })
                })
                .key(format!("{q}-{o}"))
            })
            .collect();
        // "Something else" is the last option: picked, it opens a text field under it. Enter goes on to the next question,
        // or on the last sends the answers once every question has one.
        let (toggle, field_request, sent) = (request.id.clone(), request.id.clone(), request.id.clone());
        let other_picked = draft.other_picked(q);
        let other_line = row().prop("gap", "m").prop("align", "center").child(choice_mark(multi, other_picked)).child(text("Something else").prop("weight", "medium").prop("grow", true));
        rows.push(list_button([other_line], move || chat::edit(&toggle, |draft| draft.toggle_other(q, multi))).key(format!("{q}-other")));
        if other_picked {
            let field = text_input("Other", draft.other(q), move |said| chat::edit(&field_request, |draft| draft.set_other(q, said, multi)))
                .prop("placeholder", "Type your answer")
                .prop("autoFocus", true)
                .prop("grow", true)
                .on("onKeyDown", move |event| {
                    if event["key"] != "Enter" {
                        return;
                    }
                    if last {
                        chat::submit(&sent);
                    } else {
                        chat::edit(&sent, |draft| {
                            if draft.has_answer(q) {
                                draft.step = q + 1;
                            }
                        });
                    }
                })
                .key(format!("other-{q}"));
            // Set in to the words above, past the mark.
            rows.push(row().key(format!("other-row-{q}")).child(stack().prop("width", 24)).child(field));
        }
        // The preview of the option last clicked, as Claude Code shows the focused one, and a field for notes with the answer.
        let preview = draft.previewed(q, options).and_then(|o| options[o].preview.as_deref()).map(|preview| {
            let shown = markdown(preview);
            let shown = if shown.count() > BUDGET / 8 { text(truncate(preview, 8_000)) } else { shown };
            card().prop("variant", "raised").key(format!("preview-{q}")).child(shown)
        });
        let notes_request = request.id.clone();
        let notes = text_input("Notes", draft.notes(q), move |said| chat::edit(&notes_request, |draft| draft.set_notes(q, said)))
            .prop("placeholder", format!("Notes for {agent} (optional)"))
            .key(format!("notes-{q}"));
        // The header is quiet context over the question, not a chip that reads as a button.
        let header = question.header.as_deref().filter(|header| !header.is_empty()).map(|header| muted(header.to_uppercase()).prop("size", "small").prop("weight", "medium"));
        body.push(
            stack()
                .prop("gap", "m")
                .key(format!("q-{q}"))
                .child(stack().prop("gap", "xs").maybe(header).child(crate::code_words::inline(&question.text).prop("weight", "strong")))
                .child(list().children(rows))
                .maybe(preview)
                .child(notes),
        );
    }
    // Each question has an answer: a choice picked or words typed.
    let ready = (0..count).all(|q| draft.has_answer(q));
    let (skip, submit, back, next) = (request.id.clone(), request.id.clone(), request.id.clone(), request.id.clone());
    let title = if count > 1 { format!("{agent} has {count} questions · {} of {count}", step + 1) } else { request.title.clone() };
    let label = |effect, or: &'static str| option_of(request, effect).map_or(or, |option| option.label.as_str());
    let mut actions = vec![button(label(wire::Effect::Deny, "Skip"), "outline", false, move || chat::skip(&skip))];
    if count > 1 && step > 0 {
        actions.push(button("Back", "outline", false, move || chat::edit(&back, |draft| draft.step = step - 1)));
    }
    if last {
        actions.push(button(label(wire::Effect::AllowOnce, "Submit"), "default", false, move || chat::submit(&submit)).prop("disabled", !ready));
    } else {
        actions.push(button("Next", "default", false, move || chat::edit(&next, |draft| draft.step = step + 1)).prop("disabled", !draft.has_answer(step)));
    }
    confirm(title, body, actions)
}

/// The plan as Markdown, to approve, or to send back with what to change.
fn plan_node(request: &wire::Request, draft: &Draft, c: &Chat) -> Node {
    let plan = request.detail.as_deref().unwrap_or_default();
    let shown = markdown(plan);
    let shown = if shown.count() > BUDGET / 4 { text(truncate(plan, 20_000)) } else { shown };
    let keep = request.id.clone();
    // Each way to go ahead, by the option's id; the one that lets the most through is the solid one.
    let approvals = request.options.iter().filter(|option| option.effect != wire::Effect::Deny).map(|option| {
        let (id, mode) = (request.id.clone(), option.id.clone());
        let variant = if option.effect == wire::Effect::AllowSession { "default" } else { "secondary" };
        button(option.label.as_str(), variant, false, move || chat::approve_plan(&id, &mode)).key(option.id.as_str())
    });
    let actions = row()
        .prop("gap", "s")
        .prop("wrap", true)
        .prop("justify", "end")
        .child(button(crate::plan_doc_view::revise_label(c), "outline", false, move || chat::keep_planning(&keep)))
        .children(approvals);
    card().prop("variant", "raised").child(
        stack()
            .prop("gap", "m")
            .child(row().prop("gap", "s").prop("align", "center").child(text(request.title.as_str()).prop("weight", "strong").prop("grow", true)).maybe(crate::plan_doc_view::card_link(c, plan)))
            .child(shown)
            .children(request.feedback.then(|| feedback_field(&request.id, draft, "What to change", "What to change in the plan, to keep planning")))
            .child(actions),
    )
}

/// The message box, floating at the foot: what you type, then a paperclip to attach images, the pickers, and Send or Stop.
fn composer(c: &Chat) -> Node {
    let running = c.state == State::Running;
    // A stopped thread takes a message, which starts it again.
    let open = running || (c.thread_stopped && c.state == State::Ended);
    // Claude Code's suggested next message shows as grey text in the empty box, and Tab fills the box with it.
    let suggested = chat::suggested(c);
    let agent = crate::link::agent_name(c.provider.as_deref());
    let reply = format!("Reply to {agent}…");
    let reads_after_step = format!("{agent} reads it after its current step (Enter)");
    let field = Node::new("Textarea")
        .prop("label", "Message")
        .prop("placeholder", suggested.unwrap_or(if c.session.walk().end == 0 { "Ask anything. @ files, / commands" } else { reply.as_str() }))
        .prop("takesTab", suggested.is_some() || chat::takes_tab(c))
        // Older Wings ignore this and highlight the first command, so Enter inserts it.
        .prop("autoHighlight", chat::mid_matches(c).is_none_or(|(_, found)| found.is_empty()))
        // Shift-Tab goes to the next permission mode, and Up and Down from the first and last line recall prompts.
        .prop("takesShiftTab", true)
        .prop("historyKeys", true)
        .prop("variant", "bare")
        .prop("rows", 2)
        .prop("submitOnEnter", true)
        .prop("autoFocus", true)
        .prop("value", c.draft.as_str())
        .prop("disabled", !open)
        .on("onChange", |event| {
            if !chat::typed(event["value"].as_str().unwrap_or_default()) {
                wings_plugin::ui::unchanged();
            }
        })
        .on("onPasteImage", chat::paste_image)
        .prop("pasteLimit", chat::paste_limit(c))
        .on("onPasteRefused", chat::paste_refused)
        .on("onKeyDown", |event| {
            let shift = event["shiftKey"] == true;
            match event["key"].as_str() {
                Some("Enter") => chat::send(),
                Some("Tab") if shift => chat::cycle_mode(),
                Some("Tab") => chat::tab(),
                Some("Escape") => chat::escape(),
                Some("ArrowUp") => {
                    if !chat::take_queued() {
                        chat::recall_older()
                    }
                }
                Some("ArrowDown") => chat::recall_newer(),
                _ => {}
            }
        });
    // One round button, as chat apps have: a square to stop while Claude works and nothing is typed, else an arrow to send.
    // What you send while Claude works waits in the queue.
    let typed = !c.draft.trim().is_empty() || !c.images.is_empty() || !c.review.is_empty();
    let action = if c.session.working && !typed {
        button("", "default", false, chat::stop).prop("size", "icon-sm").prop("label", "Stop").prop("title", "Stop").child(icon(14, 2.0, &[STOP]))
    } else {
        button("", "default", false, chat::send)
            .prop("size", "icon-sm")
            .prop("label", if c.session.working { "Queue" } else { "Send" })
            .prop("title", if c.session.working { reads_after_step.as_str() } else { "Send (Enter)" })
            .prop("disabled", !open || !typed)
            .child(icon(14, 2.0, &[SEND]))
    };
    // A key to press, drawn as a keycap, not a button that looks like one more control in the row. The keycap alone: with
    // its "to use it" the full row ran under the send button.
    let tab = suggested.map(|_| {
        row()
            .prop("align", "center")
            .child(badge("Tab", None).prop("title", "Press Tab to use the suggested message"))
            // A gap before the send button, which the hint butted against.
            .child(stack().prop("width", 6))
            .key("tab")
    });
    // A plus, as the board has it: a ghost icon button that attaches images.
    let attach = button("", "ghost", false, chat::attach)
        .prop("size", "icon-sm")
        .prop("round", true)
        .prop("label", "Attach images")
        .prop("title", "Attach images")
        .prop("disabled", !running)
        .child(icon(24, 2.0, &icons::PLUS).prop("size", 16));
    let controls = row()
        .prop("gap", "xs")
        .prop("align", "center")
        .child(attach)
        .children(pickers(c))
        .child(stack().prop("grow", true))
        .maybe(tab)
        .child(action.prop("round", true));
    // The field with the slash commands or files that match what you typed, which the app shows as a list over the page
    // that the arrows move through and Enter picks from, as a combobox's. Keyed, so the field stays the same one as the
    // list comes and goes, and keeps the keyboard.
    let field = stack().prop("gap", "s").key("message").child(field.prop("grow", true).key("field")).maybe(suggestions(c));
    let message_box = card().prop("variant", "well").maybe(keep_notes(c)).maybe(review_chips(c)).maybe(pasted(c)).child(field).child(controls);
    // Reading an older part, the conversation ends at the bar in a line of text cut through: a hairline makes it an edge, and the
    // button over the message box has room round it.
    let older = c.until.is_some();
    Node::new("Bar").prop("edge", if older { "top" } else { "none" }).child(
        stack()
            .prop("gap", if older { "m" } else { "s" })
            .prop("maxWidth", column_of(c))
            .maybe(crate::pills::row_of(c))
            .maybe(crate::goal_view::chip(c))
            .maybe(crate::mods_view::above_prompt(c))
            .maybe(queued(c))
            .maybe(crate::helpers_strip::strip(c))
            .maybe(crate::peers::strip(c))
            .maybe(crate::thread_mail::asks_strip(c))
            .maybe(crate::trust::declined_line(c))
            .maybe(crate::signin::ending_line(c))
            .child(message_box)
            .maybe(crate::mods_view::under_prompt(c)),
    )
}

/// Whether the usage capsule is drawn under the session panel's card (the panel is open in the chat); else it sits under the
/// message box: the panel is collapsed to its rail or put away.
fn usage_in_panel(c: &Chat) -> bool {
    side_shown(c) && !side_railed(c)
}

/// Context, the 5-hour limit and the week as three small raised pills, floating under the session panel's card or, where
/// there is none, under the message box.
fn usage_row(c: &Chat) -> Option<Node> {
    // Three raised pills: Context blue, the 5-hour limit green and the week amber, each
    // going amber or red as it fills. Resets show after the percent; the full detail and the cache clock are in the tooltips,
    // which the chat redraws every `CACHE_TICK_MS` while Wings is in front.
    let mut segments: Vec<Node> = Vec::new();
    // While Claude Code is still to say them, the segments show a dash, which the numbers replace when they come.
    let waiting = c.input.is_some();
    let now = wings_plugin::host::now();
    let cache = crate::ring::cache(c, now as u64);
    let limits = crate::ring::limits_of(c);
    if let Some(wire::ContextUsage { used, window: most }) = c.session.conversation.usage.context {
        let percent = used * 100 / most.max(1);
        let tip = match &cache {
            Some(warm) => format!("Context is {percent}% full · {warm}. The prompt cache keeps what Claude has read, so the next message is cheaper and quicker while it is warm"),
            None => format!("Context is {percent}% full"),
        };
        segments.push(usage_pill("Context", Some(percent), (70, 90), "info", None, None, tip, Panel::Context));
    } else if waiting {
        segments.push(usage_pill("Context", None, (70, 90), "info", None, None, "Context, while Claude Code is still to say it".into(), Panel::Context));
    }
    for &(label, used, resets) in &limits {
        let (name, long, hue) = if label == "5h" { ("5-hour", "The 5-hour limit", "success") } else { ("Week", "The weekly limit", "warn") };
        let mut tip = match resets {
            Some(ms) if label == "5h" => format!("{long} is {used}% used · resets {}", clock(ms)),
            Some(ms) => format!("{long} is {used}% used · resets {} {}", WEEKDAYS[local(ms as i64).weekday as usize % 7], clock(ms)),
            None => format!("{long} is {used}% used"),
        };
        // Whether the rate so far runs the limit out before the reset: a tick on the ring where an even pace would be, and the
        // tone, from the poll's numbers, so nothing redraws for it between polls.
        let window = if label == "5h" { pace::FIVE_HOUR_MS } else { pace::SEVEN_DAY_MS };
        let paced = pace::pace(used as f64, resets, window, now);
        if let Some(paced) = &paced {
            tip = format!("{tip}. {}", paced.say());
        }
        segments.push(usage_pill(name, Some(used), (80, 95), hue, resets.map(|ms| until(ms, now)), paced, tip, Panel::Usage));
    }
    // Whether Claude Code has answered the chat's own request for the limits stays the session's: an answer with none
    // sends no `usage` frame.
    if waiting && !c.session.limits_answered && limits.is_empty() {
        for (name, hue) in [("5-hour", "success"), ("Week", "warn")] {
            segments.push(usage_pill(name, None, (80, 95), hue, None, None, format!("The {name} limit, while Claude Code is still to say it"), Panel::Usage));
        }
    }
    if segments.is_empty() {
        return None;
    }
    // Each its own raised pill, wrapping onto a second line where the room is short.
    Some(row().prop("gap", "s").prop("wrap", true).prop("align", "center").children(segments.into_iter().map(|segment| wings_plugin::ui::pill([segment]))).key("usage"))
}

/// While you read an older part of a long session or have scrolled up from the end, a small round arrow floating over the
/// foot of the conversation, back to the newest.
fn latest(c: &Chat) -> Option<Node> {
    (c.until.is_some() || c.scrolled_up).then(|| {
        let arrow = button("", "outline", false, || chat::with(show_latest))
            .prop("size", "icon")
            .prop("round", true)
            .prop("label", "Jump to the latest")
            .prop("title", "Jump to the latest")
            .child(icon(14, 1.5, &[DOWN]));
        stack().prop("floatBottom", true).key("latest").child(arrow)
    })
}

/// What went wrong with keeping what the tab holds: a comment that didn't fit, and a save Wings refused.
fn keep_notes(c: &Chat) -> Option<Node> {
    let notes: Vec<Node> = [(&c.review_note, "keep-review"), (&c.save_error, "keep-save"), (&c.image_note, "keep-picture")]
        .into_iter()
        .filter_map(|(note, key)| {
            let said = match key {
                "keep-save" => format!("This tab couldn't be saved, so it would open again without what changed: {}", note.as_deref()?),
                _ => note.clone()?,
            };
            Some(notice("warn", said).key(key))
        })
        .collect();
    (!notes.is_empty()).then(|| stack().prop("gap", "xs").children(notes))
}

/// The comments left in Wings' diff viewer, above the message that will carry them: how many and on how many files, a chip
/// for each with its file and line and a cross to take it back, and one to take them all off.
fn review_chips(c: &Chat) -> Option<Node> {
    if c.review.is_empty() {
        return None;
    }
    let chips = c.review.iter().enumerate().map(|(at, comment)| {
        button("", "outline", false, move || chat::remove_review(at))
            .prop("size", "sm")
            .prop("label", format!("Remove the comment on {}", comment.place()))
            .prop("title", comment.body.chars().take(200).collect::<String>())
            .child(text(comment.chip()))
            .child(icon(12, 2.0, &[CLOSE]))
            .key(format!("review-{at}"))
    });
    let clear = button("Clear", "ghost", false, chat::clear_review).prop("size", "sm").prop("label", "Remove all the comments").key("review-clear");
    Some(row().prop("gap", "s").prop("wrap", true).prop("align", "center").child(muted(crate::review::summary(&c.review)).key("review-summary")).children(chips).child(clear))
}

/// The pictures pasted into the message, as thumbnails above its text, each with a cross to take it out.
fn pasted(c: &Chat) -> Option<Node> {
    crate::pictures_view::pasted(&c.images, chat::remove_image)
}

/// What the collapsed panel says: the folder and branch, and what the working tree changed, as the open panel's first rows do.
fn rail_place(c: &Chat) -> Option<String> {
    match (c.folder.is_empty(), &c.branch) {
        (true, _) => None,
        (false, Some(branch)) => Some(format!("{} · {branch}", c.folder)),
        (false, None) => Some(c.folder.clone()),
    }
}

/// The floating pane's width for the pill, as wide as what it says (about 6.3 points a character at the small size, which is
/// an estimate: the pane has a width, not a size from its content), up to the panel's own width.
fn rail_width(c: &Chat) -> u32 {
    let place = rail_place(c).map_or("Session".len(), |place| place.chars().count());
    let changes = chat::changes(c).map_or(0, |total| format!("+{} −{}", total.added, total.removed).chars().count() + 1);
    let badge = if live_in_side(c) > 0 { 30 } else { 0 };
    // The pane's padding either side, the button's, the chevron and the gaps.
    (24 + 40 + 20 + (place as u32 + changes as u32) * 63 / 10 + badge).clamp(120, RAIL_MOST)
}

/// The collapsed panel: one pill, as tall as a header control, that says the folder, branch and changes and opens the panel
/// when pressed. Nothing when the panel has nothing to say.
fn rail(c: &Chat, no_sections: bool) -> Option<Node> {
    let live = live_in_side(c);
    if no_sections && live == 0 {
        return None;
    }
    let place = rail_place(c).unwrap_or_else(|| "Session".to_owned());
    let title = if live == 0 { "Expand the side panel".to_owned() } else { format!("Expand the side panel, {live} running") };
    let mut face = row().prop("gap", "s").prop("align", "center").child(text(place.as_str()).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("grow", true));
    if let Some(total) = chat::changes(c) {
        let (added, removed) = (total.added, total.removed);
        face = face.child(fact(format!("+{added}"), "success")).child(fact(format!("−{removed}"), "danger"));
    }
    if live > 0 {
        face = face.child(badge(live.to_string(), Some("info")));
    }
    face = face.child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14));
    Some(button("", "outline", false, || chat::set_side_rail(false)).prop("size", "sm").prop("label", "Expand the side panel").prop("title", title.as_str()).child(face).key("side-rail"))
}

/// The panel on the right, quiet beside the conversation: a header with the button that collapses it, the folder and
/// branch, and the sections below, in a raised card. Collapsed, it is a slim rail with the button that opens it again and
/// how many things run in it. Nothing when there is nothing to say yet. The terminals Claude opened are in the dock instead
/// (`dock.rs`).
fn side(c: &Chat) -> Vec<Node> {
    let (cards, capsule) = side_parts(c);
    cards.into_iter().chain(capsule).collect()
}

/// `side` as the panel's cards and the usage capsule under them, which float apart where the panel sits above the conversation.
fn side_parts(c: &Chat) -> (Vec<Node>, Option<Node>) {
    let sections = side_sections(c, true);
    if side_railed(c) {
        return (rail(c, sections.is_empty()).into_iter().collect(), None);
    }
    // The usage capsule floats under the card, outside it, with a gap the pane's own gap makes.
    let capsule = usage_row(c);
    if sections.is_empty() {
        return (Vec::new(), capsule);
    }
    let collapse = icon_button("Collapse the side panel", &icons::CHEVRON_RIGHT, || chat::set_side_rail(true)).tooltip("Collapse the side panel to a rail");
    let top = row().prop("align", "center").child(inset(muted("Session").prop("size", "small")).prop("grow", true)).child(collapse).key("side-collapse");
    // Taller than the room it has, the card keeps its edge and its sections scroll inside it.
    let body = stack().prop("gap", "m").child(top).children(sections);
    let summary = if side_inline(c) {
        card().prop("variant", "raised").child(wings_plugin::ui::scroll_within(INLINE_HEIGHT, [body]))
    } else {
        card().prop("variant", "raised").prop("scroll", true).child(body)
    };
    (vec![summary], capsule)
}

/// The session panel's sections, which the chat draws in its own card: the
/// folder and branch when `place`, what the working tree changed, how full the context is
/// and how much of your plan's limits is used, the background tasks, the folders you added, the pull requests and issues the
/// conversation names, the panes plugins opened, and the session's subagents, each of which opens in the sidebar. Those with
/// nothing to say are left out.
pub(crate) fn side_sections(c: &Chat, place: bool) -> Vec<Node> {
    let small = |said: String| text(said).prop("size", "small");
    let mut sections: Vec<Node> = Vec::new();
    let mut head = stack().prop("gap", "xs");
    let place = place.then(|| match (c.folder.is_empty(), &c.branch) {
        (true, _) => None,
        (false, Some(branch)) => Some(format!("{} · {branch}", c.folder)),
        (false, None) => Some(c.folder.clone()),
    });
    if let Some(Some(place)) = place {
        head = head.child(inset(small(place.clone()).prop("tone", "muted").prop("truncate", true).prop("title", place)));
    }
    // What the repo has uncommitted, with git's counts; where the folder is in no repo, what Claude changed.
    if let Some(total) = chat::changes(c) {
        let (added, removed, elsewhere) = (total.added, total.removed, total.elsewhere);
        // Outside a git repo, the files Claude changed outside the folder aren't the folder's changes: they are counted apart.
        let elsewhere = (elsewhere > 0).then(|| small(format!("+{elsewhere} elsewhere")).prop("tone", "muted"));
        head = head.child(
            list_button(
                [small(format!("Changes · {}", plural(total.files, "file"))).prop("grow", true)]
                    .into_iter()
                    .chain(elsewhere)
                    .chain([fact(format!("+{added}"), "success"), fact(format!("−{removed}"), "danger")]),
                chat::review_changes,
            )
            .prop("title", "Review the uncommitted changes in the diff viewer"),
        );
        // A click shows Wings' Changes sidebar, which lists the folder's whole working tree.
        head = head.child(list_button([small("Open Changes".into()).prop("grow", true).prop("tone", "muted")], chat::open_changes).prop("title", "Open Changes"));
    }
    sections.push(head);
    sections.extend(crate::pull_view::section(c));
    sections.extend(crate::blocked::section(c));
    sections.extend(crate::bookmarks::section(c));
    sections.extend(crate::plan_doc_view::section(c));
    sections.extend(crate::tasks_view::section(c));
    sections.extend(crate::scheduled_view::section(c));
    sections.extend(crate::fork_view::folders(c));
    sections.extend(crate::refs_view::section(c));
    sections.extend(crate::mods_view::panes(c));
    sections.extend(subagents(c));
    // A stack with nothing in it takes room: leave out the sections that have nothing.
    sections.into_iter().filter(|section| section.count() > 1).collect()
}

/// What the Session pane holds, the rest of what the side panel's card did besides the changes (the Changes pane), the
/// subagents and blocked calls (the Blocked pane): the pull requests and issues the conversation names, bookmarks, the plan,
/// background and scheduled tasks, the folders you added, mentioned files, and the panes plugins opened. Those with nothing
/// to say are left out.
pub(crate) fn session_sections(c: &Chat) -> Vec<Node> {
    let mut sections: Vec<Node> = Vec::new();
    sections.extend(crate::pull_view::section(c));
    sections.extend(crate::bookmarks::section(c));
    sections.extend(crate::plan_doc_view::section(c));
    sections.extend(crate::tasks_view::section(c));
    sections.extend(crate::scheduled_view::section(c));
    sections.extend(crate::fork_view::folders(c));
    sections.extend(crate::refs_view::section(c));
    sections.extend(crate::mods_view::panes(c));
    sections.into_iter().filter(|section| section.count() > 1).collect()
}

/// One segment of the usage capsule: a small ring, the label and percent in the segment's hue (`hue`, a tone) and, muted,
/// when it resets (`soon`). The hue gives way to amber or red from `levels`, as the bar did, and from the `pace` of a limit:
/// amber when its rate ends the window close to the limit, red when it runs out first. A tick on the ring marks where an
/// even pace would be, and an arrow after the percent says the use is above that line while the pace is amber or red.
/// A press opens `panel`.
fn usage_pill(label: &str, percent: Option<u64>, levels: (u64, u64), hue: &'static str, soon: Option<String>, paced: Option<pace::Pace>, tip: String, panel: Panel) -> Node {
    let tone = match percent {
        Some(p) if p >= levels.1 => "danger",
        Some(p) if p >= levels.0 && hue != "warn" => "warn",
        _ => hue,
    };
    let tone = match paced.and_then(|paced| paced.tone()) {
        Some("danger") => "danger",
        Some(_) if tone != "danger" => "warn",
        _ => tone,
    };
    let above = if paced.is_some_and(|paced| paced.ahead && paced.tone().is_some()) { " ↑" } else { "" };
    let shown = percent.map_or("—".to_owned(), |percent| format!("{percent}%"));
    let small = |said: String| text(said).prop("size", "small");
    let face = button("", "ghost", false, || {})
        .prop("size", "xs")
        .child(usage_ring(percent.unwrap_or(0) as f64, tone, paced.map(|paced| paced.expected)))
        .child(small(format!("{label} {shown}{above}")).prop("tone", tone))
        .maybe(soon.map(|soon| small(format!("· {soon}")).prop("tone", "muted")));
    face.prop("title", tip).on("onClick", move |_| chat::open_panel(panel)).key(label)
}

/// A small donut, `percent` of its circle drawn in `tone` over a faint track, and, with `line`, a thin tick across the ring
/// at that percent: where an even pace would be.
fn usage_ring(percent: f64, tone: &str, line: Option<f64>) -> Node {
    let (c, r) = (7.0_f64, 5.0_f64);
    let angle = (percent.clamp(0.0, 99.9) / 100.0) * std::f64::consts::TAU;
    let (x, y) = (c + r * angle.sin(), c - r * angle.cos());
    let arc = format!("M {c} {} A {r} {r} 0 {} 1 {x:.2} {y:.2}", c - r, u8::from(angle > std::f64::consts::PI));
    let mut shapes = vec![serde_json::json!(["circle", { "cx": c, "cy": c, "r": r, "opacity": 0.2 }])];
    if percent > 0.0 {
        shapes.push(serde_json::json!(["path", { "d": arc }]));
    }
    if let Some(line) = line {
        let angle = (line.clamp(0.0, 100.0) / 100.0) * std::f64::consts::TAU;
        let at = |radius: f64| (c + radius * angle.sin(), c - radius * angle.cos());
        let (round, ((x1, y1), (x2, y2))) = (|n: f64| (n * 100.0).round() / 100.0, (at(3.0), at(6.9)));
        shapes.push(serde_json::json!(["line", { "x1": round(x1), "y1": round(y1), "x2": round(x2), "y2": round(y2), "strokeWidth": 1.2 }]));
    }
    Node::new("Svg")
        .prop("viewBox", "0 0 14 14")
        .prop("size", 12)
        .prop("tone", tone)
        .prop("fill", "none")
        .prop("stroke", "currentColor")
        .prop("strokeWidth", 2.0)
        .prop("strokeLinecap", "round")
        .prop("shapes", shapes)
}

/// How long until `at` (ms): "45m", "2h 10m", and from a day out the weekday it falls on.
fn until(at: f64, now: f64) -> String {
    let minutes = ((at - now) / 60_000.0).max(0.0) as u64;
    match minutes {
        0..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h {}m", minutes / 60, minutes % 60),
        _ => WEEKDAYS[local(at as i64).weekday as usize % 7].to_owned(),
    }
}

/// A session panel section you can fold: `rows` under `title` (put the count in it, which shows when it is closed too). Its
/// state is kept per `key` for every chat and every restart (`prefs::panel_closed`), in the chat's panel and in Wings'
/// sidebar alike. Closed, it sends no rows. Wings before 0.2.60 draws it open.
pub(crate) fn fold(c: &Chat, key: &'static str, title: impl Into<String>, rows: impl IntoIterator<Item = Node>) -> Node {
    let open = !c.panel_closed.iter().any(|shut| shut == key);
    let rows: Vec<Node> = if open { rows.into_iter().collect() } else { Vec::new() };
    wings_plugin::ui::section_folding(title, None, open, move |open| chat::set_panel_open(key, open), rows).key(format!("fold-{key}"))
}

/// A `fold` whose rows are all listed, in a column that scrolls inside itself past `LIST_HEIGHT` (Wings before 0.2.75 draws
/// it at full height).
pub(crate) fn fold_list(c: &Chat, key: &'static str, title: impl Into<String>, rows: impl IntoIterator<Item = Node>) -> Node {
    fold(c, key, title, [wings_plugin::ui::scroll_within(LIST_HEIGHT, rows)])
}

/// A section's heading, in the inset a list button has, so the heading and the rows under it share one left edge: a button
/// is drawn 7 points in from its container, a bare heading is not.
pub(crate) fn heading(title: impl Into<String>) -> Node {
    inset(Node::new("Heading").text(title))
}

/// `content` in the same inset as a row that is a list button, without being one: a button nothing presses.
pub(crate) fn inset(content: Node) -> Node {
    Node::new("ListButton").prop("disabled", true).child(content)
}

/// A row's lead icon (a spinner, a mark) in a box of one width, so the text after it starts at one x whichever it is.
pub(crate) fn lead(mark: Node) -> Node {
    stack().prop("width", 16).child(row().prop("justify", "center").prop("align", "center").child(mark))
}

/// The subagents this session started, from its Task calls: each with its model, whether it runs, and how long it has or
/// took, and a click opens its conversation in the sidebar. The newest few, as the panel is small.
fn subagents(c: &Chat) -> Option<Node> {
    let tasks: Vec<&Tool> = c.session.helper_calls().collect();
    if tasks.is_empty() {
        return None;
    }
    let running = tasks.iter().filter(|tool| subagent_runs(tool, c)).count();
    let title = if running > 0 { format!("Subagents · {running} running") } else { format!("Subagents · {} done", tasks.len()) };
    // Each listed is a row the page sends: a session of hundreds lists the newest.
    let hidden = tasks.len().saturating_sub(SUBAGENTS_LISTED);
    let earlier = (hidden > 0).then(|| muted(format!("{} earlier, not listed", plural(hidden, "subagent"))).prop("size", "small").key("earlier"));
    let rows = earlier.into_iter().chain(tasks.iter().skip(hidden).map(|tool| subagent_row(tool, c)));
    Some(fold_list(c, "subagents", title, rows))
}

/// The background task a subagent's call started, when it went to the background.
fn background_of<'a>(tool: &Tool, c: &'a Chat) -> Option<&'a Task> {
    c.session.tasks.iter().find(|task| !task.call.is_empty() && task.call == tool.id)
}

/// A subagent runs until its call's result, or for one in the background, until its task ends: the call is answered the
/// moment it is launched.
pub(crate) fn subagent_runs(tool: &Tool, c: &Chat) -> bool {
    background_of(tool, c).map_or(c.session.runs(tool), |task| task.ended.is_none())
}

pub(crate) fn subagent_row(tool: &Tool, c: &Chat) -> Node {
    let sub = c.session.subagents.get(&tool.id);
    let background = background_of(tool, c);
    let running = subagent_runs(tool, c);
    let failed = background.map_or(matches!(tool.output, Some((_, true))), |task| task.ended.as_deref() == Some("failed"));
    let mark = match (running, failed) {
        (true, _) => spinner(),
        (false, _) if background.is_none() && c.session.was_interrupted(tool) => text("–").prop("tone", "muted"),
        (false, true) => text("✗").prop("tone", "danger"),
        (false, false) => text("✓").prop("tone", "success"),
    };
    let model = sub.and_then(|sub| sub.reported_model.as_deref()).map(model_name);
    let name = if tool.summary.is_empty() { "Subagent" } else { tool.summary.as_str() };
    let ran = background.filter(|task| task.ended.is_some() && task.started > 0).map(|task| task.ended_at.saturating_sub(task.started));
    // "Haiku 5.5 · 12s", while it runs (the app counts the seconds up) and when it is done, in one small muted text.
    let lapse = match (running, sub.filter(|sub| sub.started > 0)) {
        // A resumed background agent counts from when it woke, not from its first run.
        (true, Some(sub)) => Some(Err(background.filter(|task| task.started > 0).map_or(sub.started, |task| task.started))),
        (false, Some(sub)) => Some(Ok(took(ran.unwrap_or(sub.last.saturating_sub(sub.started))))),
        (false, None) => ran.map(|ms| Ok(took(ms))),
        _ => None,
    };
    // What `task_progress` counted: "Haiku 5.5 · 7 tool calls · 12s".
    let seen = c.session.meter.agents.get(&tool.id);
    let calls = seen.filter(|seen| seen.tool_uses > 0).map(|seen| plural(seen.tool_uses as usize, "tool call"));
    let model = match (model, calls) {
        (Some(model), Some(calls)) => Some(format!("{model} · {calls}")),
        (model, calls) => model.or(calls),
    };
    // Its kind, from the progress line or else the call's own input: "Explore · Haiku 5.5 · 7 tool calls · 12s".
    let kind = seen.and_then(|seen| seen.kind.as_deref()).or_else(|| tool.input.fields.iter().find(|(name, _)| name == "subagent_type").map(|(_, kind)| kind.as_str()));
    let model = match (kind, model) {
        (Some(kind), Some(model)) => Some(format!("{kind} · {model}")),
        (Some(kind), None) => Some(kind.to_owned()),
        (None, model) => model,
    };
    // Its latest step, under the facts while it runs: its own status when Claude Code writes one, else the tool it last called.
    let step = seen.filter(|_| running).and_then(|seen| seen.summary.clone().or_else(|| seen.last_tool.as_ref().map(|tool| format!("Last step: {tool}"))));
    let facts = match (model, lapse) {
        (Some(model), Some(Ok(time))) => Some(muted(format!("{model} · {time}"))),
        (Some(model), Some(Err(since))) => Some(muted(model).prop("since", since)),
        (None, Some(Ok(time))) => Some(muted(time)),
        (None, Some(Err(since))) => Some(muted("Working").prop("since", since)),
        (Some(model), None) => Some(muted(model)),
        (None, None) => None,
    }
    .map(|facts| facts.prop("size", "small"));
    let facts = match (facts, step) {
        (Some(facts), Some(step)) => Some(stack().prop("gap", "xs").child(facts).child(muted(step.clone()).prop("size", "small").prop("clamp", true).prop("title", step))),
        (None, Some(step)) => Some(muted(step.clone()).prop("size", "small").prop("clamp", true).prop("title", step)),
        (facts, None) => facts,
    };
    let line = entry(Entry { lead: Some(mark), title: text(name).prop("size", "small").prop("clamp", true).prop("title", name), detail: facts, trailing: crate::refused::badge_for(c, &tool.id) }).key(tool.id.as_str());
    opens_in_sidebar(line, c, &tool.id)
}

/// A helper's row that can be clicked to show its conversation in the sidebar, once Claude Code has said its agent's id.
pub(crate) fn opens_in_sidebar(line: Node, c: &Chat, id: &str) -> Node {
    match crate::subagent_relay::can_open(c, id) {
        true => {
            let id = id.to_owned();
            line.on("onClick", move |_| crate::tasks_view::open_subagent(&id)).prop("title", "Its conversation, in the sidebar")
        }
        false => line,
    }
}

/// How long a call ran, as "0.4s", "4.2s", "21s", "1m 12s", "1h 4m": the counting time's own form, so a call keeps its look as it ends.
pub(crate) fn ran_for(ms: u64) -> String {
    match ms {
        0..10_000 => format!("{:.1}s", ms as f64 / 1000.0),
        _ => took(ms),
    }
}

/// How long, as "21s", "2m 5s", "1h 4m".
pub fn took(ms: u64) -> String {
    let seconds = ms / 1000;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {}s", seconds / 60, seconds % 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];


/// The messages waiting for the agent to finish, each with Send now and a way to take it back.
fn queued(c: &Chat) -> Option<Node> {
    if c.session.queued.is_empty() {
        return None;
    }
    let agent = crate::link::agent_name(c.provider.as_deref());
    let rows = c.session.queued.iter().map(|queued| {
        let (now, remove) = (queued.uuid.clone(), queued.uuid.clone());
        // A Claude Code plugin's own command isn't read at Claude's next step: Claude Code holds it until the turn ends.
        let held = c.session.runs_after_turn(&queued.text);
        // A message from a subagent's tab says what you sent, not how Claude is asked to pass it on.
        let shown = crate::actions::relayed_note(&queued.text);
        let said_text = shown.as_deref().unwrap_or(queued.text.as_str());
        // The text takes the room the buttons leave and is cut short in it, so a long message keeps them in the card. The
        // app adds More only while it is cut short.
        let said = if queued.text.is_empty() {
            muted(plural(queued.images.len(), "image"))
        } else {
            text(said_text).prop("truncate", true).prop("expandable", true).prop("title", queued_tip(said_text))
        };
        // From the top: an expanded message is many lines, and More or Less, Send now and the cross sit on its first. The app
        // centres that line in a button's height, so the labels are level on one line too.
        row()
            .prop("gap", "xs")
            .prop("align", "start")
            .child(stack().prop("grow", true).child(said).maybe(held.then(|| muted(HELD_NOTE))))
            // Sent now, Claude Code still holds a plugin's command for about 5 s and stops Claude's turn for it.
            .maybe((!held).then(|| button("Send now", "ghost", false, move || chat::send_now(&now)).prop("size", "sm").prop("title", format!("{agent} puts what it runs aside and reads it now"))))
            .child(
                button("", "ghost", false, move || chat::unqueue(&remove))
                    .prop("size", "icon-sm")
                    .prop("label", "Remove")
                    .prop("title", "Remove")
                    .child(icon(14, 2.0, &[CLOSE])),
            )
            .key(queued.uuid.as_str())
    });
    // The card's line is about the messages Claude reads at its next step, so it goes when only held commands wait.
    let read_soon = c.session.queued.iter().filter(|queued| !c.session.runs_after_turn(&queued.text)).count();
    Some(card().maybe((read_soon > 0).then(|| muted(queued_note(read_soon, &agent)))).child(stack().prop("gap", "xs").children(rows)))
}

/// The most of a queued message its tooltip shows: a big paste filled the screen with it.
const QUEUED_TIP: usize = 300;

/// The tooltip of a queued message: its start, cut short with an ellipsis when it is long.
fn queued_tip(said: &str) -> String {
    match said.char_indices().nth(QUEUED_TIP) {
        Some((end, _)) => format!("{}…", said[..end].trim_end()),
        None => said.to_owned(),
    }
}

/// What a queued Claude Code plugin command says under its text.
const HELD_NOTE: &str = "Runs when Claude finishes";

/// The queue card's line: one message is read, several are read together.
fn queued_note(count: usize, agent: &str) -> String {
    if count == 1 { format!("{agent} reads it after its current step") } else { format!("{agent} reads them after its current step") }
}

/// The value of the menu's Ultracode switch, which no model and effort (`model@effort`) can be.
pub(crate) const ULTRACODE: &str = "ultracode:toggle";
const ULTRACODE_DETAIL: &str = "Runs big tasks as workflows. Costs more.";

/// The model menu, as Claude Code's `/model` and Claude Desktop's picker: a Model group with each model once, and an
/// Effort group with the levels the chosen model takes, the permission mode after it. The button says both, as
/// "Opus 5.5 · High".
pub(crate) fn pickers(c: &Chat) -> Vec<Node> {
    let session = &c.session;
    let mut pickers = Vec::new();
    // The agent first, so the row reads agent, model, permission.
    pickers.extend(crate::agents::picker(c));
    if !session.models.is_empty() {
        let (options, label) = model_menu(session);
        let mut menu = select("Model and effort", &[], "", |picked| match picked {
            ULTRACODE => chat::toggle_ultracode(),
            _ => match picked.split_once(':') {
                Some((MODEL, model)) => chat::pick_model(model),
                Some((EFFORT, effort)) => chat::pick_effort(effort),
                _ => {}
            },
        })
        .prop("variant", "ghost")
        .prop("options", options)
        .prop("display", label);
        // The Model row in use is the value, so a Wings that doesn't know the groups still checks the model.
        if let Some(model) = session.current_model().or_else(|| session.models.iter().find(|model| model.value == "default")) {
            menu = menu.prop("value", format!("{MODEL}:{}", model.value));
        }
        if session.options.ultracode_available {
            menu = menu.prop("badge", if session.options.ultracode { "Ultracode" } else { "" });
        }
        pickers.push(menu);
    }
    // Which agent Claude Code runs as, until there is a message: Claude Code takes it only as it starts, so a pick restarts it.
    if !session.options.agent_types.is_empty() && session.walk().end == 0 && !session.working {
        pickers.push(agent_menu(c));
    }
    // Fast mode, for a model that has it: a lit button while it is on.
    if session.current_model().is_some_and(|model| model.fast) {
        let options = &session.options;
        let title = match (&options.fast_blocked, options.fast) {
            (Some(why), _) => format!("Fast mode can't be used: {}", why.replace('_', " ")),
            (None, true) => "Fast mode is on. Click to turn it off".to_owned(),
            (None, false) => "Fast mode: faster replies that use more of your limits".to_owned(),
        };
        let fast = button("", if options.fast { "secondary" } else { "ghost" }, false, chat::toggle_fast)
            .prop("size", "icon-sm")
            .prop("label", if options.fast { "Fast mode, on" } else { "Fast mode" })
            .prop("title", title.as_str())
            .prop("disabled", options.fast_blocked.is_some())
            .child(icon(24, 2.0, &FAST).prop("size", 14));
        pickers.push(fast);
    }
    if session.options.styles.len() > 1 {
        let options: Vec<(String, String)> = session.options.styles.iter().map(|style| (style.clone(), style_label(style))).collect();
        let value = session.options.style.clone().unwrap_or_default();
        pickers.push(named_select("Output style", &options, &value, chat::pick_style));
    }
    if let Some(mode) = &session.mode {
        let options: Vec<(String, String)> = MODES.iter().map(|(value, name)| (value.to_string(), name.to_string())).collect();
        pickers.push(select("Permission mode", &options, mode, chat::pick_mode).prop("variant", "ghost"));
    }
    pickers.extend(crate::pull_view::create_button(c));
    pickers.extend(crate::worktree::button_node(c));
    pickers
}

/// Lucide's `bot`, on the agent button.
const BOT: [&str; 6] = ["M12 8V4H8", "M6 8h12a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2v-8a2 2 0 0 1 2-2z", "M2 14h2", "M20 14h2", "M15 13v2", "M9 13v2"];

/// The agent Claude Code starts as: a quiet robot until one is picked, then its name. "No agent" as a picker's label took
/// the room the message box's other buttons needed, which were cut to a few letters.
fn agent_menu(c: &Chat) -> Node {
    let glyph = icon(24, 2.0, &BOT).prop("size", 14);
    let trigger = match c.agent_type.as_deref() {
        None => Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").child(glyph),
        Some(name) => Node::new("Button").prop("variant", "ghost").prop("size", "sm").child(glyph).child(text(own_name(name)).prop("truncate", true)),
    }
    .prop("label", "Start as an agent")
    .prop("title", "Start as an agent. Picking one restarts Claude Code in this chat");
    let none = Node::new("Button").key("agent:").on("onClick", |_| chat::pick_agent("")).text("No agent");
    let agents = c.session.options.agent_types.iter().map(|(name, _)| {
        let picked = name.clone();
        Node::new("Button").key(format!("agent:{name}")).on("onClick", move |_| chat::pick_agent(&picked)).text(name.as_str())
    });
    Node::new("Menu").key("agent").child(trigger).child(none).children(agents)
}

/// A plugin's style by its own name: in full (`concise-output:concise-output`) with a "Style:" before it, it crammed the
/// message box's other buttons to a few letters each.
fn own_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, own)| own)
}

/// An output style's name as the picker shows it: `concise-output` as "Concise output", `default` as "Default".
fn style_label(style: &str) -> String {
    let words = own_name(style).replace(['-', '_'], " ");
    let mut letters = words.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// A quiet `select` whose plugin styles say under their name in the menu which plugin they come from.
fn named_select(title: &str, options: &[(String, String)], value: &str, on_change: impl Fn(&str) + 'static) -> Node {
    let named: Vec<serde_json::Value> = options
        .iter()
        .map(|(value, label)| match value.rsplit_once(':') {
            Some((plugin, _)) => serde_json::json!({ "value": value, "label": label, "detail": plugin }),
            None => serde_json::json!({ "value": value, "label": label }),
        })
        .collect();
    select(title, options, value, on_change).prop("variant", "ghost").prop("options", named)
}

/// Lucide's `smartphone`, on the Remote Control button.
const PHONE: [&str; 2] = ["M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z", "M12 18h.01"];

/// The header's Remote Control, once Claude Code runs: a quiet button that turns it on, and while it is on a lit one with a
/// menu to open the chat on claude.ai, copy its link or turn it off, as Claude Code's own indicator does. In the header, not
/// the message box, whose row ran out of room with it there.
fn remote_button(c: &Chat) -> Option<Node> {
    use crate::remote::Remote;
    c.session.id.as_ref()?;
    // Off it is a row of the "…" menu; on, or turning on, it shows, as it says the chat is on claude.ai.
    if c.session.remote == Remote::Off {
        return None;
    }
    let glyph = || icon(24, 2.0, &PHONE).prop("size", 16);
    Some(match &c.session.remote {
        Remote::Off => button("", "ghost", false, chat::toggle_remote)
            .prop("size", "icon-sm")
            .prop("label", "Remote Control")
            .prop("title", "Remote Control: go on with this chat from claude.ai or the Claude app")
            .child(glyph()),
        Remote::Connecting => button("", "ghost", true, || {}).prop("size", "icon-sm").prop("label", "Remote Control").prop("title", "Turning Remote Control on"),
        Remote::Disconnecting(_) => button("", "ghost", true, || {}).prop("size", "icon-sm").prop("label", "Remote Control").prop("title", "Turning Remote Control off"),
        Remote::On(url) => {
            // The lit icon alone, as the header's other buttons: named, it took the chat's title's room.
            let trigger = Node::new("Button")
                .prop("variant", "secondary")
                .prop("size", "icon-sm")
                .prop("label", "Remote Control")
                .prop("title", "Remote Control is on: this chat is on claude.ai and in the Claude app")
                .child(glyph());
            let (open, copied) = (url.clone(), url.clone());
            let items = vec![
                Node::new("Button").key("open").on("onClick", move |_| wings_plugin::host::open_url(&open)).text("Open on claude.ai"),
                Node::new("Button").key("copy").on("onClick", move |_| drop(wings_plugin::host::copy_text(&copied))).text("Copy link"),
                Node::new("Button").key("off").on("onClick", |_| chat::toggle_remote()).text("Turn off Remote Control"),
            ];
            Node::new("Menu").child(trigger).children(items)
        }
    })
}

/// Lucide's `ellipsis`, on the header's "…" menu.

const ELLIPSIS: [&str; 3] = ["M11 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0", "M18 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0", "M4 12a1 1 0 1 0 2 0a1 1 0 1 0-2 0"];

/// The "…" menu's row for Remote Control while it is off: turning it on.
fn remote_item(c: &Chat) -> Option<Node> {
    use crate::remote::Remote;
    c.session.id.as_ref()?;
    (c.session.remote == Remote::Off).then(|| menu_item("Remote Control", chat::toggle_remote).prop("title", "Remote Control: go on with this chat from claude.ai or the Claude app"))
}

/// Lucide's `circle-user-round`, on the header's account button.
const ACCOUNT: [&str; 3] = ["M18 20a6 6 0 0 0-12 0", "M8 10a4 4 0 1 0 8 0a4 4 0 1 0-8 0", "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0"];

/// An account as the header names it: by its email, else its name. Two accounts signed in with one email (Claude Code's
/// default config folder and another) read the same, so each of those also says its name.
fn account_label(account: &wings_plugin::host::AccountChoice, accounts: &[wings_plugin::host::AccountChoice]) -> String {
    let name = account.name.as_deref().unwrap_or("default");
    match &account.email {
        Some(email) if accounts.iter().filter(|other| other.email.as_ref() == Some(email)).count() > 1 => format!("{email} · {name}"),
        Some(email) => email.clone(),
        None => account.name.clone().unwrap_or_else(|| "Default account".to_owned()),
    }
}

/// The header's account button, with 2 or more accounts: the one the chat runs under by its email, and a menu of them
/// all with that one checked. Picking another starts a new chat under it.
fn account_menu(c: &Chat) -> Option<Node> {
    if c.accounts.len() < 2 {
        return None;
    }
    let current = c.accounts.iter().find(|account| account.current);
    let shown = current.map_or_else(|| "Project's account".to_owned(), |account| account_label(account, &c.accounts));
    let title = format!("Claude account: {shown}. Pick another to start a new chat under it");
    let glyph = icon(24, 2.0, &ACCOUNT).prop("size", 16);
    let trigger = Node::new("Button").prop("variant", "ghost").prop("label", "Claude account").prop("title", title.as_str());
    // A pill with the account's name, which the person picks by. Only the glyph where the header has no room for it: the
    // a tab too narrow to set the chat beside the panel (`inset`), where the chat's
    // name was cut to a few letters. The name is in the tooltip then.
    let trigger = match c.narrow == Some(true) && !c.inset {
        true => trigger.prop("size", "icon-sm").child(glyph),
        false => trigger.prop("size", "sm").child(glyph).child(text(shown.as_str()).prop("truncate", true)),
    };
    let items = c.accounts.iter().map(|account| {
        let label = account_label(account, &c.accounts);
        let value = account.name.clone().unwrap_or_else(|| chat::DEFAULT_ACCOUNT.to_owned());
        let picked = account.current;
        // The one in use closes the menu and changes nothing.
        Node::new("Button").key(value.clone()).prop("pressed", picked).on("onClick", move |_| if !picked { chat::pick_account(&value) }).text(label)
    });
    Some(Node::new("Menu").prop("align", "end").child(trigger).children(items.collect::<Vec<_>>()))
}

/// A model row's value in the menu is `model:<value>`, an effort row's `effort:<level>`, a heading's `heading:<name>`.
const MODEL: &str = "model";
const EFFORT: &str = "effort";

/// The model menu's rows and the button's label. A "Select model" heading, then each model once with its description,
/// the one in use checked, the older ones Claude Code folds in a "More models" row that opens them. Then one Effort row that says the level and opens the levels that model takes, the one shown
/// checked; a model with none has no such row. A "Recommended" pill shows on it while the level is the one Claude Code
/// starts that model on, once known. Ultracode, while Claude Code offers it, is a switch at the end. The label is the model,
/// then its effort.
fn model_menu(session: &Session) -> (Vec<serde_json::Value>, String) {
    use serde_json::json;
    let current = session.current_model().or_else(|| session.models.iter().find(|model| model.value == "default"));
    let mut rows = vec![json!({ "value": "heading:model", "label": "Select model", "heading": true })];
    let row = |model: &crate::session::Model| {
        let checked = current.is_some_and(|current| current.value == model.value);
        let mut row = json!({ "value": format!("{MODEL}:{}", model.value), "label": model.name, "checked": checked });
        if !model.description.is_empty() {
            row["detail"] = json!(model.description);
        }
        row
    };
    let (more, main): (Vec<_>, Vec<_>) = session.models.iter().partition(|model| model.overflow);
    rows.extend(main.into_iter().map(row));
    if !more.is_empty() {
        let mut fold = json!({ "value": "more:open", "label": "More models", "options": more.iter().map(|model| row(model)).collect::<Vec<_>>() });
        if let Some(model) = current.filter(|model| model.overflow) {
            fold["trailing"] = json!(model.name);
        }
        rows.push(fold);
    }
    let shown = session.shown_effort();
    let effort_label = shown.as_deref().filter(|_| current.is_some_and(|model| !model.efforts.is_empty())).map(effort_name);
    if let (Some(current), Some(level)) = (current.filter(|model| !model.efforts.is_empty()), shown.as_deref()) {
        let levels: Vec<_> = current.efforts.iter().map(|effort| json!({ "value": format!("{EFFORT}:{effort}"), "label": effort_name(effort), "checked": effort == level })).collect();
        let mut row = json!({ "value": "effort:open", "label": "Effort", "trailing": effort_name(level), "options": levels });
        if Some(level) == session.recommended_effort().as_deref() {
            row["pill"] = json!("Recommended");
        }
        rows.push(row);
    }
    if session.options.ultracode_available {
        rows.push(json!({ "value": ULTRACODE, "label": "Ultracode", "detail": ULTRACODE_DETAIL, "toggle": session.options.ultracode }));
    }
    // The button says the model and its effort, "Opus 5.5 · High"; a model without effort says its name only.
    let label = match (current, effort_label) {
        (Some(model), Some(effort)) => format!("{} · {effort}", model.name),
        (Some(model), None) => model.name.clone(),
        _ => String::new(),
    };
    (rows, label)
}

/// An effort as the menu says it: "xhigh" is "Extra high".
pub(crate) fn effort_name(effort: &str) -> String {
    if effort == "xhigh" { "Extra high".into() } else { capital(effort) }
}

/// What the message box suggests for what you typed: the slash commands that match a `/`, else the files that match an
/// `@word` (and the terminals that open), else the issues that match a `#word`, as a combobox's options, each a name with what it is beside it.
fn suggestions(c: &Chat) -> Option<Node> {
    let option = |key: &str, label: String, detail: &str, pick: Box<dyn Fn()>| {
        let chip = chip(label, false, move || pick()).key(key);
        if detail.is_empty() { chip } else { chip.child(muted(truncate(detail, 100)).prop("size", "small")) }
    };
    let mid = chat::mid_matches(c).map(|(_, found)| found).unwrap_or_default();
    let commands = chat::command_matches(c);
    let files = chat::mention_matches(c).map(|(_, found)| found).unwrap_or_default();
    let terminals = chat::terminal_matches(c);
    let options: Vec<Node> = if !mid.is_empty() {
        // Partway through the message: Tab, or an arrow and Enter, write the name in. The field sends `autoHighlight: false`, so
        // nothing is highlighted until an arrow moves and Enter sends the message as typed.
        mid.into_iter()
            .map(|command| {
                let name = command.name.clone();
                let chip = chip(format!("/{}", command.name), false, move || chat::insert_mid_command(&name)).key(&command.name);
                if command.description.is_empty() { chip } else { chip.child(muted(truncate(&command.description, 100)).prop("size", "small")) }
            })
            .collect()
    } else if !commands.is_empty() {
        // A command with other names shows them as Claude Code's menu does, `/clear (reset, new)`, and one that runs only in
        // a terminal says so: picking it says it again in the conversation.
        commands
            .into_iter()
            .map(|command| {
                let name = command.name.clone();
                let label = if command.aliases.is_empty() { format!("/{}", command.name) } else { format!("/{} ({})", command.name, command.aliases.join(", ")) };
                let detail = if command.terminal { format!("Terminal only · {}", command.description) } else { command.description.clone() };
                option(&command.name, label, &detail, Box::new(move || chat::insert_command(&name)))
            })
            .collect()
    } else if !files.is_empty() || !terminals.is_empty() {
        // A folder ends in `/`: its name is the last part before that, with its parent beside it.
        let paths = files.into_iter().map(|path| {
            let (dir, name) = path.trim_end_matches('/').rsplit_once('/').unwrap_or(("", path.trim_end_matches('/')));
            let name = if path.ends_with('/') { format!("{name}/") } else { name.to_owned() };
            let picked = path.to_owned();
            option(path, name, dir, Box::new(move || chat::insert_mention(&picked)))
        });
        let panes = terminals.into_iter().map(|pane| {
            let picked = crate::terminals::mention(&pane);
            let key = picked.clone();
            option(&key, picked.clone(), &pane.detail, Box::new(move || chat::insert_mention(&picked)))
        });
        paths.chain(panes).collect()
    } else if let Some((_, found)) = chat::issue_matches(c) {
        // The key or number, with the title and the status muted beside it.
        found
            .into_iter()
            .map(|issue| {
                let picked = issue.id.clone();
                option(&issue.id, issue.id.clone(), &format!("{} · {}", issue.title, issue.status), Box::new(move || chat::insert_issue(&picked)))
            })
            .collect()
    } else if !c.draft.starts_with('/') && c.issues.loading() && crate::issues::active(&c.draft).is_some() {
        // Nothing to pick until the lists arrive.
        vec![muted("Loading issues…").prop("size", "small").key("loading")]
    } else {
        return None;
    };
    (!options.is_empty()).then(|| row().prop("gap", "s").prop("wrap", true).prop("align", "center").children(options))
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod choice_mark_tests {
    use super::*;

    #[test]
    fn a_round_mark_and_a_box_are_drawn_the_same_size_and_filled_when_picked() {
        let drawn = |multi, picked| wings_plugin::ui::tree_json(choice_mark(multi, picked));
        for (multi, picked) in [(false, false), (false, true), (true, false), (true, true)] {
            let mark = drawn(multi, picked);
            assert_eq!(mark["type"], "Svg");
            assert_eq!(mark["props"]["size"], 16);
            assert_eq!(mark["props"]["tone"], if picked { "info" } else { "muted" });
            assert_eq!(mark["props"]["shapes"].as_array().unwrap().len(), if picked { 2 } else { 1 });
        }
    }
}

#[cfg(test)]
mod composer_place_tests {
    use super::*;

    /// The id of the message box in what the page draws.
    fn message_id(nodes: &[serde_json::Value]) -> Option<u64> {
        nodes.iter().find_map(|node| {
            if node["type"] == "Textarea" && node["props"]["label"] == "Message" {
                return node["id"].as_u64();
            }
            node["children"].as_array().and_then(|kids| message_id(kids))
        })
    }

    fn drawn_id() -> u64 {
        let (tree, _) = wings_plugin::ui::export(view());
        message_id(tree.as_array().unwrap()).expect("a message box")
    }

    /// The app keeps what you typed in a field by the node's id, so a message box that gets a new id when the conversation
    /// draws loses the text typed before the page heard it.
    #[test]
    fn the_message_box_keeps_its_id_from_the_empty_chat_to_a_resumed_one() {
        chat::with(|c| {
            c.session = Session::default();
            c.state = State::Running;
        });
        let empty = drawn_id();
        chat::with(|c| c.session.items.push(crate::session::Item::User("Fix the build".into())));
        let resumed = drawn_id();
        chat::with(|c| c.session = Session::default());
        assert_eq!(empty, resumed);
    }

    /// The page hears that the tab is narrow only after its first draw, and the message box then moves out of the split, so it
    /// has to keep its id there too (a wide tab, the rarer one, still moves it once).
    #[test]
    fn the_message_box_keeps_its_id_when_the_page_hears_the_tab_is_narrow() {
        chat::with(|c| {
            c.session = Session::default();
            c.state = State::Running;
            c.narrow = None;
        });
        let unknown = drawn_id();
        chat::set_narrow(true, false);
        let narrow = drawn_id();
        chat::with(|c| c.narrow = None);
        assert_eq!(unknown, narrow);
    }
}

#[cfg(test)]
mod tool_tests;

#[cfg(test)]
mod card_tests;

#[cfg(test)]
mod long_message_tests {
    use super::*;

    /// Every text of a drawn node, in order.
    fn texts(node: &serde_json::Value, out: &mut Vec<String>) {
        if node["type"] == "Text" || node["type"] == "Button" {
            out.push(node["children"].as_array().into_iter().flatten().filter_map(|kid| kid["text"].as_str()).collect());
        }
        for kid in node["children"].as_array().into_iter().flatten() {
            texts(kid, out);
        }
    }

    fn drawn(said: &str, opened: bool) -> Vec<String> {
        chat::with(|c| {
            c.session = Session::default();
            c.open_outputs.clear();
            if opened {
                c.open_outputs.insert("said-0".to_owned());
            }
        });
        let node = chat::with(|c| item_node(0, Row::Message { said, pictures: &[] }, c, true)).unwrap();
        let (tree, _) = wings_plugin::ui::export(vec![node]);
        let mut out = Vec::new();
        for node in tree.as_array().unwrap() {
            texts(node, &mut out);
        }
        out
    }

    fn changelog() -> String {
        (0..900).map(|n| format!("- Fixed thing number {n} that went wrong in the editor, the shell and the settings\n")).collect()
    }

    /// The app cuts a text at 20,000 characters, so a pasted changelog of 40,000 ended mid-sentence with no way to see the rest.
    #[test]
    fn a_long_message_of_yours_can_be_read_to_its_end() {
        let said = changelog();
        assert!(said.chars().count() > 40_000);
        let folded = drawn(&said, false);
        assert!(folded.iter().any(|line| line.starts_with("Show all")), "{folded:?}");
        assert!(folded.iter().all(|line| line.chars().count() < 4_000));
        let opened = drawn(&said, true);
        assert!(opened.iter().all(|line| line.chars().count() <= 20_000), "no text is cut by the app");
        assert_eq!(opened.iter().filter(|line| !line.starts_with("Show")).cloned().collect::<String>(), said);
    }

    #[test]
    fn a_short_message_is_one_text_with_no_button() {
        assert_eq!(drawn("Fix the build", false), vec!["Fix the build"]);
    }
}

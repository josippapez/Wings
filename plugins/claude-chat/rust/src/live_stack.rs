//! The Live pane's body: a stack of cards, one per thing Claude is doing (a blocked call, the checklist, the helpers, the
//! changes). Each card's header is a button that opens that thing's full pane; a blocked call that waits comes first, then
//! the checklist, then the rest newest first; helpers that are all done and blocked calls already handled go last and fold to
//! their header. The pane comes in by itself when something starts and goes when nothing runs (`arrive`).
//!
//! Nothing here moves on a timer: a running helper's time is a text with `since` and its mark a `Spinner`, which the app draws
//! in its layers.

use wings_plugin::{
    format::{plural, truncate},
    session_provider::TaskStatus,
    ui::{Entry, Node, card, entry, icon, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    edits::relative,
    edits_view,
    pane::{self, Pane},
    session::Tool,
    view,
};

/// Lucide's `users`, on the Helpers card.
const USERS: [&str; 4] = ["M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2", "M9 11a4 4 0 1 0 0-8a4 4 0 0 0 0 8z", "M22 21v-2a4 4 0 0 0-3-3.87", "M16 3.13a4 4 0 0 1 0 7.75"];
/// The most changed files, helpers and checklist lines a card lists; the card's header opens the rest.
const FILES_LISTED: usize = 3;
const HELPERS_LISTED: usize = 4;
const TODOS_LISTED: usize = 8;

/// The things that can be in the stack.
pub const THINGS: [Pane; 4] = [Pane::Blocked, Pane::Tasks, Pane::Helpers, Pane::Changes];

/// The things that have something to show now, in no order.
pub fn things(c: &Chat) -> Vec<Pane> {
    // Not `pane::has`: it also draws the Session pane's sections, and this runs on every line Claude prints, in every frame that
    // shares `hear`, which would take the page's drawing code into each of them.
    let mut things: Vec<Pane> = THINGS
        .into_iter()
        .filter(|pane| match pane {
            Pane::Blocked => crate::blocked::any(c),
            Pane::Tasks => !c.session.conversation.tasks.is_empty(),
            Pane::Helpers => !pane::helpers(c).is_empty(),
            _ => chat::changes(c).is_some(),
        })
        .collect();
    things.extend(crate::browsing::tabs(c).map(|tab| Pane::Tab(tab.id)));
    things
}

/// How many cards the pane says it holds: a handled blocked call isn't a thing that needs anything, but it stays a card.
pub fn count(c: &Chat) -> usize {
    things(c).len() + crate::live_tools::count(c) + usize::from(background(c) > 0)
}

/// The background tasks running now that aren't a helper Claude called (those are the Helpers card): a workflow and its
/// agents, a command in the background. With the side panel gone, Live is where they show while they run.
fn background(c: &Chat) -> usize {
    let helpers = pane::helpers(c);
    c.session.tasks.iter().filter(|task| task.ended.is_none() && !task.ambient && !helpers.iter().any(|tool| tool.id == task.call)).count()
}

/// Whether the card is only its header: the helpers are all done, or no blocked call waits.
fn folded(c: &Chat, pane: Pane) -> bool {
    match pane {
        Pane::Blocked => crate::blocked::waiting(c) == 0,
        Pane::Helpers => !pane::helpers(c).iter().any(|tool| view::subagent_runs(tool, c)),
        _ => false,
    }
}

/// The cards in the order they are stacked.
pub fn order(c: &Chat) -> Vec<Pane> {
    let mut cards = things(c);
    let seen = |pane: Pane| c.live_order.iter().position(|kept| *kept == pane);
    cards.sort_by_key(|pane| {
        let group = match pane {
            Pane::Blocked if !folded(c, *pane) => 0,
            Pane::Tasks => 1,
            pane if folded(c, *pane) => 3,
            _ => 2,
        };
        // Newest first: a later arrival has a larger place; one that was there before the chat was watched is oldest.
        (group, std::cmp::Reverse(seen(*pane).map_or(0, |at| at + 1)))
    });
    cards
}

/// The pane's subtitle: how many helpers and tool calls run, else how many things it holds, and how many need you.
pub fn subtitle(c: &Chat) -> String {
    let waiting = crate::blocked::waiting(c);
    let running = busy(c) - waiting + crate::live_tools::running(c);
    let things = if running > 0 { format!("{running} running") } else { plural(count(c), "thing") };
    if waiting > 0 { format!("{things} · {waiting} needs you") } else { things }
}

/// The stack.
pub fn body(c: &Chat) -> Vec<Node> {
    // The tool calls come first, in the order they began and staying there as they end (`live_tools`); the things come after.
    let background = (background(c) > 0).then(|| crate::tasks_view::listed(c)).flatten().map(|(said, rows)| {
        let head = thing_head(&wings_plugin::ui::icons::SQUARE_TERMINAL, "muted", "Background tasks", &said, Pane::Session).key("live-head-background");
        let rows = view::inset(stack().prop("gap", "s").prop("grow", true).children(rows)).key("live-rows-background");
        card().prop("variant", "plain").key("live-background").child(stack().prop("gap", "s").child(head).child(rows))
    });
    crate::live_tools::cards(c).into_iter().chain(order(c).into_iter().map(|pane| card_of(c, pane))).chain(background).collect()
}

fn card_of(c: &Chat, pane: Pane) -> Node {
    if let Pane::Tab(id) = pane {
        return browser_card(c, id);
    }
    let (key, title, icon_paths, summary, tone): (&str, &str, &[&str], String, Option<&str>) = match pane {
        Pane::Blocked => ("blocked", "Blocked by auto mode", &pane::SHIELD, if crate::blocked::waiting(c) > 0 { "just now" } else { "allowed" }.to_owned(), Some("warn")),
        Pane::Tasks => {
            let todos = &c.session.conversation.tasks;
            let done = todos.iter().filter(|todo| todo.status == TaskStatus::Done).count();
            ("tasks", "Tasks", &pane::TASKS, format!("{done} of {}", todos.len()), None)
        }
        Pane::Helpers => {
            let listed = pane::helpers(c);
            let running = listed.iter().filter(|tool| view::subagent_runs(tool, c)).count();
            ("helpers", "Helpers", &USERS, if running > 0 { format!("{running} running") } else { format!("{} done", listed.len()) }, None)
        }
        _ => {
            let (turn, _) = chat::changes(c).expect("changes has something");
            ("changes", "Changes", &pane::DIFF, format!("{} · +{} −{}", plural(turn.files.len(), "file"), turn.added, turn.removed), None)
        }
    };
    let tone = tone.filter(|_| !folded(c, pane)).unwrap_or("muted");
    let head = thing_head(icon_paths, tone, title, &summary, pane).key(format!("live-head-{key}"));
    let rows = if folded(c, pane) && pane != Pane::Changes { Vec::new() } else { rows_of(c, pane) };
    let mut inside = stack().prop("gap", "s").child(head);
    if !rows.is_empty() {
        // In the header row's own inset, so its icon and chevron sit over the rows' marks and right edges.
        inside = inside.child(view::inset(stack().prop("gap", "s").prop("grow", true).children(rows)).key(format!("live-rows-{key}")));
    }
    card().prop("variant", if pane == Pane::Blocked && !folded(c, pane) { "raised" } else { "plain" }).key(format!("live-{key}")).child(inside)
}

/// A card's header, as the tool cards' is: its icon in a sunk tile, its name, and its summary and a chevron at the end. The whole
/// line is a button that opens the card's pane.
fn thing_head(icon_paths: &[&str], tone: &str, title: &str, summary: &str, pane: Pane) -> Node {
    let line = row()
        .prop("gap", "m")
        .prop("align", "center")
        .prop("grow", true)
        .child(crate::live_tools::tile(icon(24, 2.0, icon_paths).prop("size", 13).prop("tone", tone)))
        .child(text(title).prop("weight", "strong").prop("size", "small").prop("truncate", true).prop("grow", true))
        .child(muted(summary).prop("size", "small"))
        .child(icon(24, 2.0, &wings_plugin::ui::icons::CHEVRON_RIGHT).prop("size", 12).prop("tone", "muted"));
    wings_plugin::ui::list_button([line], move || pane::show(pane))
        .prop("label", format!("Show {}", title.to_lowercase()))
        .prop("title", format!("Open {} in full", title.to_lowercase()))
}

/// Claude's browser: the page it is on, its address, and Watch, which docks the tab, or goes to it in a tab of its own. The
/// header opens the same pane.
fn browser_card(c: &Chat, id: u32) -> Node {
    let look = crate::browsing::looked(c);
    let title = look.as_ref().map(|look| look.title.clone()).or_else(|| c.opened.iter().find(|tab| tab.id == id).map(|tab| tab.title.clone())).unwrap_or_default();
    let pane = Pane::Tab(id);
    let summary = if c.session.working { "browsing" } else { "open" };
    let head = thing_head(&crate::browsing::GLOBE, "muted", "Claude's browser", summary, pane).key(format!("live-head-browser-{id}"));
    let words = stack()
        .prop("gap", "none")
        .prop("grow", true)
        .child(text(title.as_str()).prop("size", "small").prop("truncate", true).prop("title", title.as_str()))
        .maybe(look.map(|look| muted(look.url).prop("size", "small").prop("truncate", true)));
    // In a tab of its own it is watched there: Wings never pulls it back by itself.
    let watch = if crate::browsing::is_own(c, id) {
        crate::browsing::go_to_tab_button(id, "Watch", "outline")
    } else {
        wings_plugin::ui::button("Watch", "outline", false, move || pane::show(pane)).prop("size", "sm").prop("label", "Watch").prop("title", "Dock Claude's tab beside the chat")
    };
    let line = row().prop("gap", "s").prop("align", "center").key(format!("live-browser-line-{id}")).child(words).child(watch);
    let inside = stack().prop("gap", "s").child(head).child(view::inset(stack().prop("gap", "s").prop("grow", true).child(line)).key(format!("live-rows-browser-{id}")));
    card().prop("variant", "plain").key(format!("live-browser-{id}")).child(inside)
}

fn rows_of(c: &Chat, pane: Pane) -> Vec<Node> {
    match pane {
        Pane::Blocked => crate::blocked::live_rows(c),
        Pane::Tasks => {
            let todos = &c.session.conversation.tasks;
            let shown: Vec<_> = if todos.len() > TODOS_LISTED { todos.iter().filter(|todo| todo.status != TaskStatus::Done).collect() } else { todos.iter().collect() };
            let mut rows: Vec<Node> = shown.iter().take(TODOS_LISTED).map(|todo| view::todo_line(todo, c.session.working)).collect();
            if shown.len() > TODOS_LISTED {
                rows.push(muted(format!("{} more", plural(shown.len() - TODOS_LISTED, "item"))).prop("size", "small"));
            }
            rows
        }
        Pane::Helpers => {
            let listed = pane::helpers_in_order(c);
            let more = listed.len().saturating_sub(HELPERS_LISTED);
            let mut rows: Vec<Node> = listed.iter().take(HELPERS_LISTED).map(|tool| helper_line(tool, c)).collect();
            if more > 0 {
                rows.push(muted(format!("{} more", plural(more, "helper"))).prop("size", "small"));
            }
            rows
        }
        _ => {
            let Some((turn, _)) = chat::changes(c) else { return Vec::new() };
            let more = turn.files.len().saturating_sub(FILES_LISTED);
            let mut rows: Vec<Node> = turn
                .files
                .iter()
                .take(FILES_LISTED)
                .map(|file| {
                    let shown = relative(&c.cwd, &file.path);
                    row()
                        .prop("gap", "s")
                        .prop("align", "baseline")
                        .key(format!("live-file-{}", file.path))
                        .child(text(shown).prop("mono", true).prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", file.path.as_str()))
                        .child(edits_view::counts(file.added, file.removed))
                })
                .collect();
            if more > 0 {
                rows.push(muted(format!("{} more", plural(more, "file"))).prop("size", "small"));
            }
            rows
        }
    }
}

/// A helper's row: its state, its name, one line of what it does while it runs or what it found, and its time.
fn helper_line(tool: &Tool, c: &Chat) -> Node {
    let running = view::subagent_runs(tool, c);
    let failed = !running && matches!(tool.output, Some((_, true)));
    let mark = match (running, failed) {
        (true, _) => wings_plugin::ui::spinner(),
        (false, true) => text("✗").prop("tone", "danger"),
        (false, false) => text("✓").prop("tone", "success"),
    };
    let name = if tool.summary.is_empty() { "Subagent" } else { tool.summary.as_str() };
    let seen = c.session.meter.agents.get(&tool.id);
    let sub = if running {
        seen.and_then(|seen| seen.summary.clone().or_else(|| seen.last_tool.clone())).unwrap_or_else(|| "Working".to_owned())
    } else {
        // What it found: the first line of its result, unless that is only Claude Code's receipt for a background start.
        tool.output
            .as_ref()
            .map(|(output, _)| output.as_str())
            .filter(|output| !output.starts_with("Async agent launched"))
            .and_then(|output| output.lines().map(str::trim).find(|line| !line.is_empty()))
            .map_or_else(|| "Done".to_owned(), |line| truncate(line, 120))
    };
    let sub_node = muted(sub.clone()).prop("size", "small").prop("clamp", true).prop("title", sub).prop("shimmer", running);
    let background = c.session.tasks.iter().find(|task| !task.call.is_empty() && task.call == tool.id);
    let session = c.session.subagents.get(&tool.id).filter(|sub| sub.started > 0);
    let time = match (running, session) {
        (true, Some(sub)) => Some(muted("").prop("since", background.filter(|task| task.started > 0).map_or(sub.started, |task| task.started))),
        (false, Some(sub)) if sub.last.saturating_sub(sub.started) >= 1000 => Some(muted(view::took(sub.last - sub.started))),
        _ => None,
    }
    .map(|time| time.prop("size", "small"));
    // A list row, as the Helpers view draws it, so a click can open its conversation in the sidebar.
    let line = entry(Entry { lead: Some(mark), title: text(name).prop("size", "small").prop("clamp", true).prop("title", name), detail: Some(sub_node), trailing: time }).key(format!("live-helper-{}", tool.id));
    view::opens_in_sidebar(line, c, &tool.id)
}

/// How many helpers run and blocked calls wait: what Live shows that is going on, besides Claude's own turn.
pub fn busy(c: &Chat) -> usize {
    pane::helpers(c).iter().filter(|tool| view::subagent_runs(tool, c)).count() + crate::blocked::waiting(c) + background(c)
}

/// Whether anything Live shows runs now: Claude's turn, a helper, a blocked call that waits.
pub fn running(c: &Chat) -> bool {
    c.session.working || busy(c) > 0
}

/// Live comes in by itself when something starts that it shows, and goes by itself once nothing runs, if it came by itself. It
/// comes only into a page with room for the pane beside the conversation, with nothing else open, and not after it was closed by
/// hand while things ran: that holds until the next idle moment.
///
/// `before` is what the stack held, and `ran` how many helpers ran and blocked calls waited (`busy`), before the line Claude Code
/// just printed. Only this chat's live lines come here
/// (`chat::hear`), never the transcript read back for a resumed session or the lines a restarted page rebuilds from, and
/// only what the line itself added counts.
pub fn arrive(c: &mut Chat, before: &[Pane], ran: usize) {
    let now = things(c);
    let fresh: Vec<Pane> = now.iter().copied().filter(|pane| !before.contains(pane)).collect();
    for pane in &fresh {
        if !c.live_order.contains(pane) {
            c.live_order.push(*pane);
        }
    }
    let waiting = busy(c);
    let started = waiting > ran;
    let trigger = started || fresh.iter().any(|pane| matches!(pane, Pane::Tasks | Pane::Helpers | Pane::Blocked | Pane::Tab(_)));
    if c.live_came && c.pane != Some(Pane::Live) {
        c.live_came = false;
    }
    if !trigger && !c.session.working && waiting == 0 {
        // Idle: it goes if it came by itself, and a hand's close is forgotten.
        if c.live_came {
            c.pane = None;
            c.live_came = false;
        }
        c.live_shut = false;
    } else if trigger && !c.live_shut && c.pane.is_none() && c.pane_narrow == Some(false) {
        c.pane = Some(Pane::Live);
        c.live_came = true;
    }
}

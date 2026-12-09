//! The Live pane's cards for Claude's tool calls: an edit, a test run, a command and the rest, each drawn as the picture of what
//! it is doing or did (`tool_pictures`). Live shows the calls that change or run something, not reads and searches: those stay
//! in the chat's rows. The calls of this turn come newest first and keep their place when they end (the
//! last few that ended stay); when the turn ends they go.
//!
//! A running card holds a `Spinner` and a `Text` with `since` for its counting time, so nothing here sends the page again on a
//! timer. Claude Code prints no output while a command runs, so a running card shows what the input says and waits for the
//! result.

use wings_plugin::ui::{Node, card, icon, icons, muted, row, spinner, stack, text};

use crate::{
    chat::Chat,
    session::Tool,
    tool_pictures::{self as pictures, Kind, Look, Outcome},
    view,
};

/// The most calls that ended in this turn that the pane keeps showing.
const FINISHED_SHOWN: usize = 3;

/// The git subcommands that only read the repository: their calls get no Live card.
const READING_GIT: [&str; 11] = ["status", "log", "diff", "show", "blame", "rev-parse", "ls-files", "grep", "describe", "shortlog", "reflog"];

/// Whether a call is Claude looking around rather than changing or running anything: a read, a search, a listing, or a git
/// command that only reads. Live leaves these out (`calls` keeps one that ended badly); the chat rows still show them.
fn quiet(look: &Look) -> bool {
    match look.kind {
        Kind::Read | Kind::Search | Kind::Find | Kind::List => true,
        Kind::Git => READING_GIT.contains(&look.sub.as_str()),
        _ => false,
    }
}

/// Whether the call Claude is still writing gets a card: a read or a search is known by its name alone, so it is left out. A
/// Bash call has no name that says so, so its card stays until the command is known.
fn writing_shown(c: &Chat) -> Option<&crate::session::Writing> {
    c.session.writing.as_ref().filter(|writing| c.session.working && !matches!(writing.tool.as_str(), "Read" | "Grep" | "Glob" | "LS"))
}

/// The calls of this turn the pane draws, newest first, in one list: a call keeps its place when it ends, so a card never jumps
/// from the top to the foot as its tool finishes. Of those that ended only the last `FINISHED_SHOWN` stay. Quiet calls (`quiet`)
/// are left out unless they ended badly, so a failure is never hidden. Only while the turn runs. The flag says whether the call
/// runs.
fn calls<'a>(c: &'a Chat) -> Vec<(&'a Tool, Look, bool)> {
    if !c.session.working {
        return Vec::new();
    }
    let looked: Vec<(&Tool, Look, bool)> =
        c.session.turn_tools().filter_map(|tool| pictures::look(tool, &c.cwd).map(|look| (tool, look, c.session.runs(tool)))).filter(|(tool, _, runs)| *runs || tool.output.is_some()).filter(|(_, look, _)| !quiet(look) || look.bad()).collect();
    let mut ended = looked.iter().filter(|(_, _, runs)| !runs).count();
    let mut kept: Vec<(&Tool, Look, bool)> = Vec::new();
    // From the oldest: the ended ones past the last `FINISHED_SHOWN` go.
    for call in looked {
        if !call.2 {
            if ended > FINISHED_SHOWN {
                ended -= 1;
                continue;
            }
        }
        kept.push(call);
    }
    kept.reverse();
    kept
}

/// How many cards the pane holds for tool calls.
pub fn count(c: &Chat) -> usize {
    calls(c).len() + usize::from(writing_shown(c).is_some())
}

/// How many of those run: the call Claude is still writing counts.
pub fn running(c: &Chat) -> usize {
    calls(c).iter().filter(|(_, _, runs)| *runs).count() + usize::from(writing_shown(c).is_some())
}

/// The cards, newest first: the call Claude is still writing, then the calls in the order they began.
pub fn cards(c: &Chat) -> Vec<Node> {
    let mut live: Vec<Node> = writing_shown(c).map(writing_card).into_iter().collect();
    live.extend(calls(c).iter().map(|(tool, look, _)| card_of(c, tool, look)));
    live
}

/// The header: the kind's icon, its name and its target, and what is at the end of the line.
fn head(look: &Look, tone: &str, shimmer: bool, end: Node) -> Node {
    row()
        .prop("gap", "m")
        .prop("align", "center")
        .child(tile(icon(24, 2.0, look.icon()).prop("size", 13).prop("tone", tone)))
        .child(text(look.name.as_str()).prop("weight", "strong").prop("size", "small").prop("shimmer", shimmer))
        // The target starts at its whole width and an empty box takes the room left, so a long end (a refusal's words) shares
        // the shrinking with it: a growing target started at nothing and lost all its room to the end, its "…" over the end.
        .child(text(look.target.as_str()).prop("mono", look.code_target()).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("title", look.target.as_str()))
        .child(stack().prop("grow", true))
        .child(end)
}

/// The kind's icon in a small sunk tile, 22 points, as the design's cards have it. Needs Wings 0.2.185; an older one draws the icon
/// alone in a 22 point box.
pub(crate) fn tile(mark: Node) -> Node {
    stack().prop("tile", "icon").child(mark)
}

/// The mark of a call that ended: a check or a cross in a small circle tinted in its tone. Needs Wings 0.2.185; an older one draws
/// the mark alone.
fn ended(bad: bool) -> Node {
    if bad {
        stack().prop("tile", "danger").child(icon(24, 2.4, &icons::CLOSE).prop("size", 9).prop("tone", "danger"))
    } else {
        stack().prop("tile", "success").child(icon(24, 2.4, &icons::CHECK).prop("size", 9).prop("tone", "success"))
    }
}

/// A call whose input Claude is still writing: only its name (and its path, when the stream has said it) is known.
fn writing_card(writing: &crate::session::Writing) -> Node {
    let guess = Tool { id: String::new(), name: writing.tool.clone(), summary: writing.path.clone().unwrap_or_default(), output: None, detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() };
    let look = pictures::look(&guess, "").unwrap_or_else(|| Look { kind: pictures::Kind::Other, name: writing.tool.clone(), past: writing.tool.clone(), target: String::new(), sub: String::new(), outcome: Outcome::Pending });
    let end = muted("writing the call").prop("size", "small").prop("shimmer", true);
    card().prop("variant", "plain").key("live-tool-writing").child(view::inset(head(&look, "muted", true, end).prop("grow", true)))
}

fn card_of(c: &Chat, tool: &Tool, look: &Look) -> Node {
    let running = c.session.runs(tool);
    let bad = look.bad();
    let (said, _) = pictures::said(look);
    let ran = c.session.ran_for(&tool.id).map(view::ran_for);
    let end = if running {
        // The counting time is the host's: a `since` text, never the page sent again.
        row().prop("gap", "s").prop("align", "center").child(spinner()).maybe(c.session.called_at(&tool.id).map(|start| muted("").prop("since", start).prop("size", "small")))
    } else {
        let words = match (bad, ran) {
            (true, Some(ran)) => Some(format!("{} · {ran}", said.split(" · ").next().unwrap_or_default())).filter(|_| !said.is_empty()).or(Some(ran)),
            (_, ran) => ran,
        };
        // A failure's words can be a long sentence (auto mode's refusal): cut short, with the whole in its hover, or the text
        // kept its whole line and ran past the card's edge while the target beside it shrank to nothing.
        row().prop("gap", "s").prop("align", "center").child(ended(bad)).maybe(words.map(|words| muted(words.as_str()).prop("size", "small").prop("tone", if bad { "danger" } else { "muted" }).prop("truncate", true).prop("title", words.as_str())))
    };
    let body = if running { pictures::running_body(look, tool) } else { pictures::card_body(look, tool) };
    let mut inside = stack().prop("gap", "m").child(head(look, if bad { "danger" } else { "muted" }, false, end));
    if !body.is_empty() {
        inside = inside.child(stack().prop("gap", "s").children(body).key(format!("live-tool-body-{}", tool.id)));
    }
    // In a list button's inset, as the cards after the calls have it under their header button, so every card's icon is at one x.
    card().prop("variant", "plain").key(format!("live-tool-{}", tool.id)).child(view::inset(inside.prop("grow", true)))
}

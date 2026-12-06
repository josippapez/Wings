//! The Live pane's cards for Claude's tool calls: a search, a read, an edit, a test run and the rest, each drawn as the picture
//! of what it is doing or did (`tool_pictures`). Calls that run come first, newest first, then the few that ended in this turn;
//! when the turn ends they go.
//!
//! A running card holds a `Spinner` and a `Text` with `since` for its counting time, so nothing here sends the page again on a
//! timer. Claude Code prints no output while a command runs, so a running card shows what the input says and waits for the
//! result.

use wings_plugin::ui::{Node, card, icon, icons, muted, row, spinner, stack, text};

use crate::{
    chat::Chat,
    session::Tool,
    tool_pictures::{self as pictures, Look, Outcome},
    view,
};

/// The most calls that ended in this turn that the pane keeps showing.
const FINISHED_SHOWN: usize = 3;

/// The calls of this turn the pane draws: those that run, newest first, and those that ended, newest first, at most
/// `FINISHED_SHOWN`. Only while the turn runs.
fn calls<'a>(c: &'a Chat) -> (Vec<(&'a Tool, Look)>, Vec<(&'a Tool, Look)>) {
    if !c.session.working {
        return (Vec::new(), Vec::new());
    }
    let looked: Vec<(&Tool, Look)> = c.session.turn_tools().filter_map(|tool| pictures::look(tool, &c.cwd).map(|look| (tool, look))).collect();
    let (running, ended): (Vec<_>, Vec<_>) = looked.into_iter().partition(|(tool, _)| c.session.runs(tool));
    let ended = ended.into_iter().filter(|(tool, _)| tool.output.is_some()).collect::<Vec<_>>();
    let shown = ended.len().saturating_sub(FINISHED_SHOWN);
    (running.into_iter().rev().collect(), ended.into_iter().skip(shown).rev().collect())
}

/// How many cards the pane holds for tool calls.
pub fn count(c: &Chat) -> usize {
    let (running, ended) = calls(c);
    running.len() + ended.len() + usize::from(c.session.writing.is_some() && c.session.working)
}

/// How many of those run: the call Claude is still writing counts.
pub fn running(c: &Chat) -> usize {
    calls(c).0.len() + usize::from(c.session.writing.is_some() && c.session.working)
}

/// The cards: the ones that run (the call Claude is still writing first), and the ones that ended.
pub fn cards(c: &Chat) -> (Vec<Node>, Vec<Node>) {
    let (running, ended) = calls(c);
    let mut live: Vec<Node> = c.session.writing.as_ref().filter(|_| c.session.working).map(|writing| writing_card(writing)).into_iter().collect();
    live.extend(running.iter().map(|(tool, look)| card_of(c, tool, look)));
    (live, ended.iter().map(|(tool, look)| card_of(c, tool, look)).collect())
}

/// The header: the kind's icon, its name and its target, and what is at the end of the line.
fn head(look: &Look, tone: &str, shimmer: bool, end: Node) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(view::lead(icon(24, 2.0, look.icon()).prop("size", 14).prop("tone", tone)))
        .child(text(look.name.as_str()).prop("weight", "strong").prop("size", "small").prop("shimmer", shimmer))
        .child(text(look.target.as_str()).prop("mono", look.code_target()).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("grow", true).prop("title", look.target.as_str()))
        .child(end)
}

/// A call whose input Claude is still writing: only its name (and its path, when the stream has said it) is known.
fn writing_card(writing: &crate::session::Writing) -> Node {
    let guess = Tool { id: String::new(), name: writing.tool.clone(), summary: writing.path.clone().unwrap_or_default(), output: None, detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() };
    let look = pictures::look(&guess, "").unwrap_or_else(|| Look { kind: pictures::Kind::Other, name: writing.tool.clone(), past: writing.tool.clone(), target: String::new(), sub: String::new(), outcome: Outcome::Pending });
    let end = muted("writing the call").prop("size", "small").prop("shimmer", true);
    card().prop("variant", "plain").key("live-tool-writing").child(head(&look, "muted", true, end))
}

fn card_of(c: &Chat, tool: &Tool, look: &Look) -> Node {
    let running = c.session.runs(tool);
    let bad = look.bad();
    let (said, _) = pictures::said(look);
    let ran = c.session.ran_for(&tool.id).map(view::ran_for);
    let end = if running {
        // The counting time is the host's: a `since` text, never the page sent again.
        row().prop("gap", "s").prop("align", "center").child(spinner()).maybe(c.session.called_at(&tool.id).map(|start| muted("Running").prop("since", start).prop("size", "small")))
    } else {
        let mark = if bad { icon(24, 2.0, &icons::CLOSE).prop("tone", "danger") } else { icon(24, 2.0, &icons::CHECK).prop("tone", "success") };
        let words = match (bad, ran) {
            (true, Some(ran)) => Some(format!("{} · {ran}", said.split(" · ").next().unwrap_or_default())).filter(|_| !said.is_empty()).or(Some(ran)),
            (_, ran) => ran,
        };
        row().prop("gap", "s").prop("align", "center").child(mark.prop("size", 12)).maybe(words.map(|words| muted(words).prop("size", "small").prop("tone", if bad { "danger" } else { "muted" })))
    };
    let body = if running { pictures::running_body(look, tool) } else { pictures::card_body(look, tool) };
    let mut inside = stack().prop("gap", "s").child(head(look, if bad { "danger" } else { "muted" }, false, end));
    if !body.is_empty() {
        inside = inside.child(view::inset(stack().prop("gap", "s").children(body)).key(format!("live-tool-body-{}", tool.id)));
    }
    card().prop("variant", "plain").key(format!("live-tool-{}", tool.id)).child(inside)
}

//! The card at the end of a turn that changed files (one row: "Changed 2 files +46 −2", Undo and Review), the dialog
//! Undo asks first with, and Claude's replies with file references as links (`file_links.rs`). The numbers and the patch
//! are in `edits.rs`.

use std::{cell::Cell, collections::hash_map::DefaultHasher, hash::{Hash, Hasher}};

use serde_json::json;
use wings_plugin::{
    diff, host,
    format::plural,
    markdown::{Block, markdown, parse_blocks, parse_inline, Span},
    task,
    ui::{self, Node, card, dialog as panel, muted, notice, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    edits::{Turn, relative},
    file_links::{self, Piece, Reference, pieces, resolve},
    fork_view,
    session::Item,
};

const WIDTH: u32 = 520;
/// The most files the dialog lists by name.
const FILES_SHOWN: usize = 8;

/// The card for a turn: one row, "Changed 2 files +18 −6", with Undo and Review at its right. The files themselves are in the
/// Changes pane that Review opens. `from` is the position of your message that began the turn and `end` where it ends.
pub fn card_of(c: &Chat, from: usize, end: usize, turn: &Turn) -> Node {
    let uuid = c.session.prompts.iter().find(|prompt| prompt.at == from).map(|prompt| prompt.uuid.clone());
    let undone = uuid.as_deref().is_some_and(|uuid| c.session.edits.is_undone(uuid));
    let waits = fork_view::busy(c).is_some();
    let undo = match (&uuid, undone) {
        (_, true) => Some(muted("Undone").prop("size", "small")),
        (Some(uuid), false) => {
            let uuid = uuid.clone();
            let face = row().prop("gap", "xs").prop("align", "center").child(ui::icon(24, 2.0, &crate::pane::UNDO).prop("size", 14)).child(text("Undo"));
            Some(ui::button("", "ghost", false, move || ask_undo(&uuid, from, end)).prop("size", "sm").prop("label", "Undo").prop("disabled", waits).child(face))
        }
        (None, false) => None,
    };
    let line = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(ui::icon(24, 2.0, &crate::pane::DIFF).prop("size", 16).prop("tone", "muted"))
        .child(text(format!("Changed {}", plural(turn.files.len(), "file"))).prop("weight", "strong"))
        .child(counts(turn.added, turn.removed))
        .child(stack().prop("grow", true))
        .maybe(undo)
        .child(ui::button("Review", "secondary", false, move || crate::chat::review_turn(from, end)).prop("size", "sm"));
    card().child(line).key(format!("edits-{}", c.row_key(from)))
}

pub(crate) fn counts(added: usize, removed: usize) -> Node {
    row()
        .prop("gap", "xs")
        .prop("align", "baseline")
        .child(text(format!("+{added}")).prop("mono", true).prop("size", "small").prop("tone", "success"))
        .child(text(format!("−{removed}")).prop("mono", true).prop("size", "small").prop("tone", "danger"))
}

/// The dialog Undo asks first with, while it is open.
pub fn dialog(c: &Chat) -> Option<Node> {
    let undo = c.session.edits.undo.as_ref()?;
    let names = |files: &[String]| files.iter().map(|file| relative(&c.cwd, file).to_owned()).collect::<Vec<_>>();
    let listed = undo.files.iter().take(FILES_SHOWN).map(|file| text(relative(&c.cwd, file)).prop("mono", true).prop("size", "small").prop("truncate", true).prop("title", file.as_str()).key(file.as_str()));
    let more = (undo.files.len() > FILES_SHOWN).then(|| muted(format!("{} more", plural(undo.files.len() - FILES_SHOWN, "file"))).prop("size", "small"));
    let same: Vec<String> = undo.later.iter().filter(|file| undo.files.contains(file)).cloned().collect();
    let other = undo.later.len() - same.len();
    let mut later = String::new();
    if !same.is_empty() {
        later.push_str(&format!("Later turns edited {} as well, so those edits are undone too.", names(&same).join(", ")));
    }
    if other > 0 {
        later.push_str(&format!(" Undo also puts back {} that later turns changed.", plural(other, "other file")));
    }
    let waits = fork_view::busy(c);
    let actions = row()
        .prop("gap", "s")
        .prop("wrap", true)
        .prop("justify", "end")
        .prop("align", "center")
        .child(ui::button("Cancel", "ghost", false, close_undo))
        .child(ui::button("Undo", "default", undo.waiting, confirm_undo).prop("disabled", waits.is_some() || undo.waiting));
    Some(
        panel("Undo changes", WIDTH, close_undo)
            .child(text(format!("Undo the changes to {} from this turn?", plural(undo.files.len(), "file"))))
            .child(stack().prop("gap", "none").children(listed).maybe(more))
            .child(muted("They go back to how they were before your message. The conversation stays as it is.").prop("size", "small"))
            .maybe((!later.is_empty()).then(|| notice("warn", later.trim().to_owned())))
            .maybe(waits.map(|why| notice("warn", why)))
            .maybe(undo.error.as_deref().map(|why| notice("danger", why)))
            .child(actions),
    )
}

/// Opens the dialog, from the card's Undo. Nothing is written until the dialog's button.
fn ask_undo(uuid: &str, from: usize, end: usize) {
    chat::with(|c| c.session.edits.ask_undo(uuid, from, end));
}

pub fn close_undo() {
    chat::with(|c| c.session.edits.undo = None);
}

/// The dialog's Undo: one `rewind_files` for the turn's message.
fn confirm_undo() {
    chat::write(|c, _| match fork_view::busy(c) {
        Some(_) => None,
        None => c.session.edits.confirm_undo(),
    });
}

/// Tells you in the conversation why something didn't open.
pub(crate) fn say(why: String) {
    chat::with(|c| c.session.say(Item::Error(why)));
}

/// Opens a file a reply names in your editor, at its line. Where that fails (no editor, or an older Wings), a file the
/// session changed shows in the diff viewer instead, at the line.
fn open_file(reference: &Reference) {
    let opening = host::open_file(&reference.path, reference.line);
    let reference = reference.clone();
    task::spawn(async move {
        if let Err(why) = opening.await
            && !show_changes(&reference)
        {
            say(format!("Couldn't open {}: {why}", reference.path));
        }
    });
}

/// A click on a file a reply names: the file in Wings beside the chat, at its line, or in your editor on a ⌘-click.
pub(crate) fn open_reference(reference: &Reference, clicked: &serde_json::Value) {
    if clicked["metaKey"] == true {
        return open_file(reference);
    }
    let showing = host::show_file(&reference.path, reference.line);
    let path = reference.path.clone();
    task::spawn(async move {
        if let Err(why) = showing.await {
            say(format!("Couldn't open {path}: {why}"));
        }
    });
}

/// What the session changed in the file, in the diff viewer, at the line. False when it changed nothing there.
fn show_changes(reference: &Reference) -> bool {
    let found = chat::with(|c| c.session.edits.file_patch(&reference.path, &c.cwd).map(|patch| (patch, relative(&c.cwd, &reference.path).to_owned(), c.cwd.clone(), c.folder.clone())));
    let Some((patch, path, cwd, folder)) = found else {
        return false;
    };
    let mut shown = json!({ "title": path, "subtitle": folder, "cwd": cwd, "patch": patch });
    if let Some(line) = reference.line {
        shown["focus"] = json!({ "path": path, "line": line, "side": "new" });
    }
    open(shown);
    true
}

pub(crate) fn open(shown: serde_json::Value) {
    task::spawn(async move {
        if let Err(why) = diff::open(shown).await {
            say(format!("Couldn't open the changes: {why}"));
        }
    });
}

/// Claude's text as Markdown, with the files it names as links: the project's files and the ones the session changed.
/// Without either it is the plain renderer. This repeats that renderer's blocks, which can't link a word of its own choosing.
pub fn prose(said: &str, c: &Chat) -> Node {
    let mut hasher = DefaultHasher::new();
    said.hash(&mut hasher);
    prose_in(&format!("prose-{:x}", hasher.finish()), said, c)
}

/// `prose` for text that keeps its place on the page while it changes, as a reply streaming in: `scope` names it, so its
/// code blocks keep whether you opened them (`code_view.rs`).
pub fn prose_in(scope: &str, said: &str, c: &Chat) -> Node {
    let changed = c.session.edits.files();
    // Code blocks are this renderer's: the plain one draws them without colours or a fold.
    if changed.is_empty() && c.files.is_empty() && !said.contains("```") && !said.contains("~~~") {
        return markdown(said).prop("links", true);
    }
    let known = file_links::known(changed, &c.cwd, &c.files);
    let blocks = Cell::new(0);
    // `links` also gives Wings' own links (an issue key) in every text below.
    stack().prop("gap", "m").prop("markdown", true).prop("links", true).children({
        let parsed = parse_blocks(said, 0);
        let nodes = parsed.iter().map(|block| block_node(block, c, &known, scope, &blocks)).collect();
        wings_plugin::markdown::gap_above(&parsed, nodes)
    })
}

fn block_node(block: &Block, c: &Chat, known: &dyn Fn(&str) -> bool, scope: &str, blocks: &Cell<usize>) -> Node {
    let spans = |source: &str| spans_node(source, &c.cwd, known);
    match block {
        Block::Heading(level, source) => wings_plugin::markdown::heading_node(*level, spans(source)),
        Block::Paragraph(source) => spans(source),
        Block::List { start, items, .. } => wings_plugin::markdown::list_node(*start, items, spans),
        Block::Code { lang, text: code } => {
            let at = blocks.get();
            blocks.set(at + 1);
            crate::status_view::inner_code_block(format!("{scope}-{at}"), crate::code_view::fence_language(lang), code, c)
        }
        Block::Quote(inner) => wings_plugin::markdown::quote_node(inner, |block| block_node(block, c, known, scope, blocks)),
        Block::Rule => text("────────────────").prop("tone", "muted"),
        Block::Table { head, rows } => wings_plugin::ui::table(
            std::iter::once(row().children(head.iter().map(|cell| spans(cell).prop("tone", "muted").prop("size", "small").prop("weight", "strong"))))
                .chain(rows.iter().map(|cells| row().children(cells.iter().map(|cell| spans(cell))))),
        ),
        Block::Details { summary, blocks: blocks_in } => {
            let body = stack().prop("gap", "m").children(blocks_in.iter().map(|block| block_node(block, c, known, scope, blocks)));
            Node::new("Disclosure").child(Node::new("Slot").prop("name", "summary").child(spans(summary))).child(Node::new("Slot").prop("name", "body").child(body))
        }
    }
}

/// A progress note of Claude's as one small muted line, its files still links: a finished turn's notes on their trail.
pub(crate) fn quiet_line(said: &str, c: &Chat) -> Node {
    let known = file_links::known(c.session.edits.files(), &c.cwd, &c.files);
    let words = said.split_whitespace().collect::<Vec<_>>().join(" ");
    spans_node(&words, &c.cwd, &known).prop("size", "small").prop("tone", "muted")
}

/// A line of inline Markdown, a file reference in its words or in backticks a link.
fn spans_node(source: &str, cwd: &str, known: &dyn Fn(&str) -> bool) -> Node {
    let file = |shown: &str, reference: Reference, mono: bool| {
        // The path rides along for the right-click menu (`mods_view::menu`), which offers Show in Finder for it.
        let node = Node::new("Text").prop("href", reference.path.clone()).on("onClick", move |clicked| open_reference(&reference, clicked)).text(shown);
        if mono { node.prop("mono", true) } else { node }
    };
    let mut line = Node::new("Text").prop("grow", true);
    for span in parse_inline(source) {
        line = match span {
            Span::Em(words) => line.child(Node::new("Text").prop("italic", true).text(words)),
            Span::Text(words) => pieces(cwd, &words, known).into_iter().fold(line, |line, piece| match piece {
                Piece::Text(words) => line.text(words),
                Piece::File(shown, reference) => line.child(file(&shown, reference, false)),
            }),
            Span::Code(code) => match resolve(cwd, code.trim(), known) {
                Some(reference) => line.child(file(&code, reference, true)),
                None => line.child(Node::new("Text").prop("mono", true).text(code)),
            },
            Span::Strong(words) => line.child(Node::new("Text").prop("weight", "strong").text(words)),
            Span::Del(words) => line.child(Node::new("Text").prop("tone", "muted").prop("strike", true).text(words)),
            Span::Link { text: label, href } => {
                // This renderer draws its own links, so the card the SDK's gives (`set_link_card`) is made here.
                let card = crate::refs_view::link_card(&href);
                let link = Node::new("Text").prop("href", href.as_str()).on("onClick", move |_| chat::open_link(&href)).text(label);
                line.child(match card {
                    Some(card) => wings_plugin::ui::hover_card(link, card, 300),
                    None => link,
                })
            }
        };
    }
    line
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_click_on_a_file_shows_it_in_wings_and_a_command_click_opens_it_in_the_editor() {
        let heard: Rc<RefCell<Vec<(String, Value)>>> = Rc::default();
        let calls = heard.clone();
        host::testing::answer(move |method, params| {
            calls.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        let reference = Reference { path: "/work/shop/src/cart.ts".into(), line: Some(42) };
        open_reference(&reference, &json!({ "metaKey": false }));
        open_reference(&reference, &json!({ "metaKey": true }));
        host::testing::settle();
        let asked = json!({ "path": "/work/shop/src/cart.ts", "line": 42 });
        assert_eq!(*heard.borrow(), [("showFile".to_owned(), asked.clone()), ("openFile".to_owned(), asked)]);
    }
}

//! The dialogs of `/status`, `/export` and `/btw` over the chat, and the Copy buttons of the conversation. What these
//! commands answer is shown here and never added to the conversation, apart from the note that says the export was copied.
//! Wings lets a page copy only on a click, once, so the export copies on its dialog's Copy button, not on the Enter that
//! asked for it: the text is not known until Claude Code answers.

use wings_plugin::{
    format::{MONTHS, plural},
    host,
    local_time::local,
    markdown::{code_block, markdown},
    ui::{Node, button, dialog as panel, heading, icon, icons, joined, loading, muted, notice, row, stack, text, text_input},
};

use crate::{
    chat::{self, Chat},
    commands::{Export, Section, Side},
    copy::{COPY_MAX, Part, parts},
    session::{Item, Row},
};

const WIDTH: u32 = 640;
/// The lines of the exported text the dialog previews.
const PREVIEW: usize = 12;

/// The dialog that is open, over the conversation: a side question's, else the export's, else the status.
pub fn dialog(c: &Chat) -> Option<Node> {
    let cmds = &c.session.cmds;
    if let Some(side) = &cmds.side {
        return Some(side_dialog(side));
    }
    if let Some(dialog) = crate::screens::copy_dialog(c) {
        return Some(dialog);
    }
    if let Some(export) = &cmds.export {
        return Some(match export {
            None => panel("Export", WIDTH, close_export).child(loading()),
            Some(Err(why)) => panel("Export", WIDTH, close_export).child(notice("danger", why.as_str())),
            Some(Ok(export)) => export_dialog(export),
        });
    }
    let status = cmds.status.as_ref()?;
    let body = match status {
        None => loading(),
        Some(Err(why)) => notice("danger", why.as_str()),
        Some(Ok(sections)) => stack().prop("gap", "l").children(sections.iter().map(|one| section(c, one))),
    };
    Some(panel("Status", WIDTH, close_status).child(body))
}

fn section(c: &Chat, section: &Section) -> Node {
    // Runs of labelled rows sit close together, and a sentence about them (a row with no label) is set apart from them.
    let mut runs: Vec<(bool, Vec<Node>)> = Vec::new();
    for (at, (label, value)) in section.rows.iter().enumerate() {
        let shown = shown_value(c, label, value);
        let node = match label.is_empty() {
            // A row with no label is a sentence about the ones above it.
            true => muted(value.as_str()).prop("size", "small").key(at.to_string()),
            false => row()
                .prop("gap", "m")
                .prop("align", "baseline")
                .child(stack().prop("width", 150).child(muted(label_of(label))))
                .child(stack().prop("grow", true).child(text(shown.as_str()).prop("truncate", true).prop("title", value.as_str())))
                .key(at.to_string()),
        };
        match runs.last_mut() {
            Some((labelled, nodes)) if *labelled == !label.is_empty() => nodes.push(node),
            _ => runs.push((!label.is_empty(), vec![node])),
        }
    }
    let title = (!section.title.is_empty()).then(|| heading(3, section.title.as_str()));
    let runs = runs.into_iter().map(|(_, nodes)| stack().prop("gap", "s").children(nodes));
    // More room between a run and the sentence under it than inside a run.
    stack().prop("gap", "l").maybe(title).children(runs)
}

/// A row's value as the chat shows it elsewhere: the model by the name the composer gives it, a folder from `~` or from
/// the chat's folder.
fn shown_value(c: &Chat, label: &str, value: &str) -> String {
    match label_of(label) {
        "Model" => {
            let models = &c.session.models;
            models.iter().find(|m| m.resolved == value && m.value != "default").or_else(|| models.iter().find(|m| m.resolved == value)).map_or(value, |m| m.name.as_str()).to_owned()
        }
        "Folder" => crate::fork_view::shown_path(&c.cwd, value),
        _ => value.to_owned(),
    }
}

/// A row's label in plain words: Claude Code names the folder `cwd`.
fn label_of(label: &str) -> &str {
    if label.eq_ignore_ascii_case("cwd") { "Folder" } else { label }
}

/// The side question and its answer, as Claude Code's own `/btw` shows them: apart from the conversation. The panel's
/// earlier exchanges are above, and under the last answer a field asks a follow-up that goes on from them.
fn side_dialog(side: &Side) -> Node {
    let answer = match &side.answer {
        None => loading(),
        Some(Err(why)) => notice("danger", why.as_str()),
        Some(Ok(reply)) if reply.text.trim().is_empty() => muted("Claude had nothing to add."),
        Some(Ok(reply)) => markdown(&reply.text),
    };
    let earlier = side.history.iter().enumerate().map(|(at, (question, said))| {
        stack()
            .prop("gap", "s")
            .key(format!("earlier-{at}"))
            .child(text(question.as_str()).prop("weight", "medium"))
            .child(if said.trim().is_empty() { muted("Claude had nothing to add.") } else { markdown(said) })
    });
    let ready = matches!(side.answer, Some(Ok(_)));
    let follow = ready.then(|| {
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .child(
                stack().prop("grow", true).child(
                    text_input("Follow up", &side.follow, edit_follow)
                        .prop("placeholder", "Ask a follow-up")
                        .prop("autoFocus", true)
                        .on("onKeyDown", |event| {
                            if event["key"] == "Enter" {
                                ask_follow();
                            }
                        }),
                ),
            )
            .child(button("Ask", "default", false, ask_follow).prop("disabled", side.follow.trim().is_empty()))
    });
    panel("Side question", WIDTH, close_side).child(
        stack()
            .prop("gap", "m")
            .children(earlier)
            .child(text(side.question.as_str()).prop("weight", "medium"))
            .child(answer)
            .maybe(follow)
            .child(muted("This isn't added to the conversation.").prop("size", "small")),
    )
}

fn edit_follow(said: String) {
    chat::with(|c| {
        if let Some(side) = &mut c.session.cmds.side {
            side.follow = said;
        }
    });
}

/// Asks the follow-up in the panel's field, from Enter or the Ask button.
fn ask_follow() {
    chat::write(|c, n| c.session.side_follow_up(n));
}

fn export_dialog(export: &Export) -> Node {
    if export.text.trim().is_empty() {
        return panel("Export", WIDTH, close_export).child(muted("There is nothing to export yet."));
    }
    let lines = export.text.lines().count();
    let shown: Vec<&str> = export.text.lines().take(PREVIEW).collect();
    let more = lines.saturating_sub(PREVIEW);
    let facts = if export.filename.is_empty() { plural(lines, "line") } else { format!("{} · {}", plural(lines, "line"), export.filename) };
    panel("Export", WIDTH, close_export).child(
        stack()
            .prop("gap", "m")
            .child(muted(facts))
            .child(code_block(&shown.join("\n")))
            .maybe((more > 0).then(|| muted(format!("{} more", plural(more, "line"))).prop("size", "small")))
            .child(row().prop("gap", "s").prop("justify", "end").child(button("Close", "outline", false, close_export)).child(button("Copy to clipboard", "default", false, copy_export))),
    )
}

fn close_status() {
    chat::with(|c| c.session.cmds.status = None);
}

fn close_export() {
    chat::with(|c| c.session.cmds.export = None);
}

fn close_side() {
    chat::with(|c| c.session.cmds.side = None);
}

/// Copies the exported conversation, from the click on the dialog's button, and says so in the conversation.
fn copy_export() {
    let text = chat::with(|c| match &c.session.cmds.export {
        Some(Some(Ok(export))) => Some(export.text.clone()),
        _ => None,
    });
    let Some(text) = text else {
        return;
    };
    let said = if text.len() > COPY_MAX {
        Item::Error(format!("The conversation is too long to copy: Wings copies up to {}. Export it from a terminal instead.", crate::copy::COPY_MAX_NAME))
    } else {
        drop(host::copy_text(&text));
        Item::Notice(format!("Copied the conversation to the clipboard ({})", plural(text.lines().count(), "line")))
    };
    chat::with(|c| {
        c.session.cmds.export = None;
        c.session.say(said);
    });
}


/// A small copy icon, a check once it was used. `key` names it among the others.
pub fn copy_button(key: &str, label: &str, c: &Chat, on_click: impl Fn() + 'static) -> Node {
    let copied = c.session.cmds.copied.as_deref() == Some(key);
    let (label, paths): (&str, &[&str]) = if copied { ("Copied", &icons::CHECK) } else { (label, &icons::COPY) };
    button("", "ghost", false, on_click).prop("size", "icon-sm").prop("label", label).prop("title", label).child(icon(24, 2.0, paths).prop("size", 14)).key(key)
}

/// The button that wraps the long lines of every reply's code, or has them scroll sideways again.
pub(crate) fn wrap_button(key: &str, c: &Chat) -> Node {
    let wrap = c.wrap_code;
    let label = if wrap { "Scroll long lines" } else { "Wrap long lines" };
    button("", if wrap { "secondary" } else { "ghost" }, false, move || drop(crate::prefs::wrap_code().set(!wrap)))
        .prop("size", "icon-sm")
        .prop("label", label)
        .prop("title", label)
        .child(icon(24, 2.0, &TEXT_WRAP).prop("size", 14))
        .key(format!("wrap-{key}"))
}

/// Lucide's `text-wrap`: lines of text, one turning back under itself.
const TEXT_WRAP: [&str; 4] = ["m16 16-3 3 3 3", "M3 12h14.5a1 1 0 0 1 0 7H13", "M3 19h6", "M3 5h18"];

/// A code block over a line with its language, a Wrap button where a line may not fit, and a Copy button. `key` names it
/// among the page's blocks.
fn copied_block(key: &str, lang: &str, code: &str, c: &Chat, on_copy: impl Fn() + 'static) -> Node {
    // A `mermaid` fence is drawn as a diagram by Wings, which has its own Show source under it; its lines aren't wrapped.
    let diagram = crate::code_view::fence_language(lang).eq_ignore_ascii_case("mermaid");
    let head = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(stack().prop("grow", true).child(muted(if lang.is_empty() { "text" } else { lang }).prop("size", "small").prop("select", false)))
        .maybe((!diagram && crate::code_view::has_long_line(key, code)).then(|| wrap_button(key, c)))
        .child(copy_button(key, "Copy this code", c, on_copy));
    let body = if diagram { wings_plugin::markdown::diagram(code, "mermaid") } else { crate::code_view::reply_block(key, code, lang, c.wrap_code) };
    stack().prop("gap", "xs").child(head).child(body).key(key)
}

/// A code block inside a quote, which a reply isn't cut at (`parts`): its Copy button copies `code`.
pub fn inner_code_block(key: String, lang: &str, code: &str, c: &Chat) -> Node {
    let (copied, text) = (key.clone(), code.to_owned());
    copied_block(&key, lang, code, c, move || copy(copied.clone(), &text))
}

/// A reply with its code blocks, each over a line with its language and a Copy button, and a Copy button under the reply
/// that copies all of it. A reply without code is Markdown as before, with the one button.
pub fn reply(at: usize, said: &str, c: &Chat) -> Node {
    let blocks = parts(said);
    let mut nodes: Vec<Node> = Vec::new();
    let mut n = 0;
    for part in &blocks {
        match part {
            // Words that name something in Wings, like an issue key, open it there.
            Part::Text(markdown_text) => nodes.push(crate::edits_view::prose(markdown_text, c)),
            Part::Code { lang, text } => {
                nodes.push(copied_block(&format!("code-{}-{n}", c.row_key(at)), lang, text, c, move || copy_code(at, n)));
                n += 1;
            }
        }
    }
    if blocks.is_empty() {
        nodes.push(crate::edits_view::prose(said, c));
    }
    // Copy, bookmark, fork and rewind sit under the turn's answer only, with when it was done: under every progress note
    // they made the notes look as finished as the answer. A progress note says its time on a hover.
    let (answers, worked) = (answers_turn(at, c), worked_after(at, c));
    let buttons = (answers && !worked).then(|| answer_buttons(at, c));
    let done = match (answers, worked) {
        (true, true) => None,
        (true, false) => done_time(at, c),
        (false, _) => done_time(at, c).map(|time| time.prop("showOnHover", true)),
    };
    let foot = row().prop("gap", "s").prop("align", "center").maybe(buttons).maybe(done);
    stack().prop("gap", "xs").prop("hoverGroup", true).child(stack().prop("gap", "m").children(nodes)).child(foot)
}

/// Whether the turn that Claude's reply at `at` is in has a "Worked for" line after it: Copy and Bookmark are in that line's
/// footer row then, under the turn's changes card, and not under the reply.
fn worked_after(at: usize, c: &Chat) -> bool {
    for (_, row) in c.session.rows_in(at + 1..) {
        match row {
            Row::Worked(..) => return true,
            Row::Message { .. } => return false,
            _ => {}
        }
    }
    false
}

/// The footer row that ends a turn, under its changes card when it has one: Copy and Bookmark for the turn's answer, then
/// `worked` ("Worked for 1m 12s"). `at` is where the "Worked for" item is.
pub fn turn_footer(at: usize, worked: Option<Node>, c: &Chat) -> Node {
    let reply = answer_before(at, c);
    let buttons = reply.map(|reply| answer_buttons(reply, c));
    let facts: Vec<Node> = worked.into_iter().chain(reply.and_then(|reply| done_time(reply, c))).collect();
    row().prop("gap", "s").prop("align", "center").maybe(buttons).maybe((!facts.is_empty()).then(|| joined(facts)))
}

/// The buttons under the answer at `at`: Copy, Bookmark, then Fork from here and Rewind to here.
fn answer_buttons(at: usize, c: &Chat) -> Node {
    row()
        .prop("gap", "xs")
        .prop("align", "center")
        .child(copy_button(&format!("reply-{}", c.row_key(at)), "Copy this reply", c, move || copy_reply(at)))
        .maybe(crate::bookmarks::toggle_button(at, c))
        .maybe(crate::fork_view::answer_actions(at, c))
}

/// When the reply at `at` was done, as a small muted time, when that is known.
fn done_time(at: usize, c: &Chat) -> Option<Node> {
    c.session.done_at(at).map(|done| muted(done_words(done as i64, host::now() as i64)).prop("size", "small").prop("select", false))
}

/// The answer of the turn whose "Worked for" row is at `at`: its last reply after your message.
pub fn answer_before(at: usize, c: &Chat) -> Option<usize> {
    c.session.rows_in(..at).rev().take_while(|(_, row)| !matches!(row, Row::Message { .. })).find_map(|(n, row)| matches!(row, Row::Reply(_)).then_some(n))
}

/// Whether Claude's reply at `at` is its turn's answer: no other reply of Claude's follows it before your next message, and
/// the turn is over when it is the newest.
fn answers_turn(at: usize, c: &Chat) -> bool {
    for (_, row) in c.session.rows_in(at + 1..) {
        match row {
            Row::Reply(_) => return false,
            Row::Message { .. } => return true,
            _ => {}
        }
    }
    !c.session.working
}

/// When a reply was done (`at`, ms since the epoch), as pointing at it says: the time today, with the date on another day.
pub(crate) fn done_words(at: i64, now: i64) -> String {
    let (at, now) = (local(at), local(now));
    let clock = format!("{:02}:{:02}", at.hour, at.minute);
    let date = format!("{} {}", at.day, MONTHS[(at.month - 1) as usize]);
    match ((at.year, at.month, at.day) == (now.year, now.month, now.day), at.year == now.year) {
        (true, _) => clock,
        (false, true) => format!("{date}, {clock}"),
        (false, false) => format!("{date} {}, {clock}", at.year),
    }
}

/// Puts `text` on the clipboard, from your click on a Copy button, and marks that button Copied.
fn copy(key: String, text: &str) {
    if text.len() > COPY_MAX {
        return chat::with(|c| c.session.say(Item::Error(format!("That is too long to copy: Wings copies up to {}.", crate::copy::COPY_MAX_NAME))));
    }
    chat::with(|c| c.session.cmds.copied = Some(key.clone()));
    drop(host::copy_text(&text));
    // One redraw after the pause puts the copy icon back; a newer copy keeps its own check.
    wings_plugin::task::spawn(async move {
        host::sleep(COPIED_FOR).await;
        forget_copied(&key);
    });
}

/// How long a Copy button stays a check.
const COPIED_FOR: u32 = 2000;

/// Ends the check of the button `key`, unless a later copy moved it to another.
fn forget_copied(key: &str) {
    chat::with(|c| {
        if c.session.cmds.copied.as_deref() == Some(key) {
            c.session.cmds.copied = None;
        }
    });
}

/// The text of the reply or report at `at`, which its Copy button copies.
pub(crate) fn said_text_at(at: usize) -> Option<String> {
    said_at(at)
}

fn said_at(at: usize) -> Option<String> {
    chat::with(|c| match c.session.row_at(at) {
        Some(Row::Reply(said)) => Some(said.to_owned()),
        Some(Row::Report { text, .. }) => Some(text.to_owned()),
        _ => None,
    })
}

pub(crate) fn copy_reply(at: usize) {
    if let Some(said) = said_at(at) {
        copy(format!("reply-{}", chat::with(|c| c.row_key(at))), &said);
    }
}

/// Copies the `n`th code block of the reply at `at`: what is inside its fence.
fn copy_code(at: usize, n: usize) {
    let code = said_at(at).and_then(|said| {
        parts(&said).into_iter().filter_map(|part| if let Part::Code { text, .. } = part { Some(text) } else { None }).nth(n)
    });
    if let Some(code) = code {
        copy(format!("code-{}-{n}", chat::with(|c| c.row_key(at))), &code);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer says when it was done beside its buttons; a progress note says it only while it is pointed at. One with
    /// no time known (a session from before) says none.
    #[test]
    fn a_reply_says_when_it_was_done_and_a_note_only_while_it_is_pointed_at() {
        use serde_json::json;
        wings_plugin::local_time::testing::zone(|_| 60);
        let found = || {
            fn texts(tree: &serde_json::Value, grouped: bool, found: &mut Vec<(bool, String)>) {
                let grouped = grouped || tree["props"]["hoverGroup"] == true;
                if tree["props"]["showOnHover"] == true {
                    found.push((grouped, tree["children"][0]["text"].as_str().unwrap_or_default().to_owned()));
                }
                tree["children"].as_array().into_iter().flatten().for_each(|child| texts(child, grouped, found));
            }
            let mut found = Vec::new();
            texts(&serde_json::to_value(chat::with(|c| wings_plugin::ui::tree_json(reply(0, "Checking.", c)))).unwrap(), false, &mut found);
            found
        };
        chat::with(|c| c.session = Default::default());
        assert!(found().is_empty());
        chat::with(|c| c.session.hear(&json!({ "type": "assistant", "timestamp": "1970-01-01T18:41:10.000Z", "message": { "id": "m1", "content": [{ "type": "text", "text": "Checking." }] } })));
        // The newest reply is the answer: its time shows.
        let answer = chat::with(|c| wings_plugin::ui::tree_json(reply(0, "Checking.", c)).to_string());
        assert!(answer.contains("\"19:41\"") && !answer.contains("showOnHover"), "{answer}");
        chat::with(|c| c.session.hear(&json!({ "type": "assistant", "timestamp": "1970-01-01T18:42:10.000Z", "message": { "id": "m2", "content": [{ "type": "text", "text": "Done." }] } })));
        assert_eq!(found(), [(true, "19:41".to_owned())]);
        chat::with(|c| c.session = Default::default());
    }

    /// A `mermaid` fence in a reply is a diagram Wings draws, under a line with its name and a Copy button; other fences
    /// stay code.
    #[test]
    fn a_mermaid_fence_in_a_reply_is_a_diagram_and_another_fence_is_code() {
        let said = "Flow:\n\n```mermaid\nflowchart LR\n  A --> B\n```\n\n```rust\nlet a = 1;\n```\n";
        let json = chat::with(|c| wings_plugin::ui::tree_json(reply(0, said, c))).to_string();
        assert_eq!(json.matches("\"type\":\"Diagram\"").count(), 1, "{json}");
        assert!(json.contains("\"kind\":\"mermaid\"") && json.contains("flowchart LR\\n  A --> B"), "{json}");
        assert_eq!(json.matches("\"type\":\"Code\"").count(), 1, "{json}");
        assert_eq!(json.matches("Copy this code").count(), 4, "each block has its Copy button, named for its label and its title: {json}");
    }

    #[test]
    fn when_a_reply_was_done_has_the_date_on_another_day() {
        wings_plugin::local_time::testing::zone(|_| 60);
        let at = |year, month, day, hour, minute| wings_plugin::local_time::at(year, month, day, hour, minute);
        let now = at(2026, 11, 30, 20, 5);
        assert_eq!(done_words(at(2026, 11, 30, 9, 4), now), "09:04");
        assert_eq!(done_words(at(2026, 11, 29, 23, 59), now), "29 Nov, 23:59");
        assert_eq!(done_words(at(2025, 11, 30, 9, 4), now), "30 Nov 2025, 09:04");
    }

    #[test]
    fn the_working_folder_is_named_in_plain_words() {
        assert_eq!(label_of("cwd"), "Folder");
        assert_eq!(label_of("Version"), "Version");
    }

    fn label(key: &str) -> String {
        let node = chat::with(|c| copy_button(key, "Copy this reply", c, || {}));
        wings_plugin::ui::tree_json(node).to_string()
    }

    #[test]
    fn a_copied_button_goes_back_to_copy_and_a_newer_copy_is_kept() {
        chat::with(|c| c.session.cmds.copied = Some("reply-1".into()));
        assert!(label("reply-1").contains("Copied"));
        // A second copy moved the check; the first copy's timer must not clear it.
        chat::with(|c| c.session.cmds.copied = Some("reply-2".into()));
        forget_copied("reply-1");
        assert!(label("reply-2").contains("Copied"));
        forget_copied("reply-2");
        assert!(label("reply-2").contains("Copy this reply"));
        assert!(!label("reply-2").contains("Copied"));
    }

    /// A long line could only be read by copying it. Its block's Wrap button wraps every block's, and back.
    #[test]
    fn a_block_with_a_long_line_has_a_button_that_wraps_every_blocks_lines_and_back() {
        use wings_plugin::ui;
        fn find(tree: &serde_json::Value, is: &dyn Fn(&serde_json::Value) -> bool, found: &mut Vec<serde_json::Value>) {
            if is(tree) {
                found.push(tree["props"].clone());
            }
            tree.as_array().or_else(|| tree["children"].as_array()).into_iter().flatten().for_each(|child| find(child, is, found));
        }
        // As `chat::start` follows the choice.
        crate::prefs::wrap_code().on_change(|wrap| chat::with(|c| c.wrap_code = *wrap));
        let said = format!("Run:\n\n```sh\necho {}\n```\n\n> Then:\n>\n> ```sh\n> pnpm test\n> ```\n", "long ".repeat(20));
        let drawn = || {
            let (tree, handlers) = ui::export(vec![chat::with(|c| reply(0, &said, c))]);
            let (mut buttons, mut blocks) = (Vec::new(), Vec::new());
            find(&tree, &|node| node["props"]["label"].as_str().is_some_and(|label| label.ends_with("long lines")), &mut buttons);
            find(&tree, &|node| node["type"] == "Code", &mut blocks);
            (buttons, blocks.iter().map(|block| block["scroll"] == true).collect::<Vec<_>>(), handlers)
        };
        let (buttons, scrolls, handlers) = drawn();
        assert_eq!(scrolls, [true, true]);
        assert_eq!(buttons.len(), 1, "only over the block that has one: {buttons:?}");
        assert_eq!(buttons[0]["label"], "Wrap long lines");
        assert!(handlers.call(buttons[0]["onClick"].as_str().unwrap(), &serde_json::Value::Null));
        let (buttons, scrolls, handlers) = drawn();
        assert_eq!(scrolls, [false, false], "every block wraps");
        assert_eq!(buttons[0]["label"], "Scroll long lines");
        assert!(handlers.call(buttons[0]["onClick"].as_str().unwrap(), &serde_json::Value::Null));
        assert_eq!(drawn().1, [true, true]);
        chat::with(|c| c.wrap_code = false);
    }

    /// Code in a quote had no Copy button.
    #[test]
    fn code_in_a_quote_has_a_copy_button_that_copies_what_is_in_it_as_code_outside_one_does() {
        use std::{cell::RefCell, rc::Rc};
        use wings_plugin::{host::testing, ui};
        let copied = Rc::new(RefCell::new(Vec::new()));
        let seen = copied.clone();
        testing::answer(move |method, params| {
            if method == "copyText" {
                seen.borrow_mut().push(params["text"].clone());
            }
            Ok(serde_json::Value::Null)
        });
        fn handlers_of(tree: &serde_json::Value, found: &mut Vec<String>) {
            if tree["props"]["label"] == "Copy this code" {
                found.extend(tree["props"]["onClick"].as_str().map(str::to_owned));
            }
            tree.as_array().or_else(|| tree["children"].as_array()).into_iter().flatten().for_each(|child| handlers_of(child, found));
        }
        for said in ["> Paste this:\n>\n> ```sh\n> one --flag\n>\n>   two\n> ```\n> Then wait.", "Before.\n\n```sh\none --flag\n\n  two\n```\nThen wait."] {
            let (tree, handlers) = ui::export(vec![chat::with(|c| reply(0, said, c))]);
            let mut buttons = Vec::new();
            handlers_of(&tree, &mut buttons);
            assert_eq!(buttons.len(), 1, "{tree}");
            chat::with(|c| c.session.set_rows(vec![Item::Text(said.into())]));
            assert!(handlers.call(&buttons[0], &serde_json::Value::Null));
            testing::settle();
            assert_eq!(copied.borrow_mut().pop().as_ref().and_then(|text| text.as_str()), Some("one --flag\n\n  two"), "{said}");
        }
        chat::with(|c| c.session.items.clear());
        chat::with(|c| c.session.cmds.copied = None);
    }

    #[test]
    fn a_text_of_a_few_megabytes_is_copied_and_one_over_the_hosts_limit_says_what_it_is() {
        chat::with(|c| c.session.items.clear());
        copy("reply-9".into(), &"x".repeat(2_000_000));
        assert_eq!(chat::with(|c| (c.session.cmds.copied.clone(), c.session.items.len())), (Some("reply-9".into()), 0), "2 MB is copied");
        copy("reply-10".into(), &"x".repeat(crate::copy::COPY_MAX + 1));
        assert!(chat::with(|c| matches!(c.session.items.last(), Some(Item::Error(text)) if text.contains("16 MB"))));
        chat::with(|c| {
            c.session.items.clear();
            c.session.cmds.copied = None;
        });
    }
}

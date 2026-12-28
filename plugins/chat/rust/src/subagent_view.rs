//! What a subagent's page shows (`subagent_tab.rs`), as a tab or in Wings' sidebar: a header that stays at the top with what
//! the subagent is for and how it stands (in a tab, the way back to the chat; in the sidebar, a button that pops it out into
//! a tab); its conversation, drawn as the chat draws Claude's; and a message box at the foot that sends through the chat.

use wings_plugin::{
    format::truncate,
    ui::{Node, button, card, empty, icon, icons, loading, muted, notice, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    session::{Row, model_name},
    subagent_tab::{self, Tab},
    view,
};

const CLOSE: &str = "M3.5 3.5l7 7M10.5 3.5l-7 7";
const ATTACH: &str = "M12.5 6.45 7.15 11.8a3.5 3.5 0 0 1-4.95-4.95l5-5a2.33 2.33 0 0 1 3.3 3.3l-5 5a1.17 1.17 0 0 1-1.65-1.65l4.95-4.95";

pub fn view() -> Vec<Node> {
    crate::code_view::start_page();
    crate::live_output::start_page();
    chat::with(|c| subagent_tab::with(|tab| vec![page(c, tab)]).unwrap_or_default())
}

/// Flush, so the conversation scrolls on its own between the header and the message box.
fn page(c: &Chat, tab: &Tab) -> Node {
    // The sidebar before the chat has said which subagent: a header and a line, and no message box.
    if tab.sidebar && tab.session.is_empty() {
        let idle = empty("No subagent open", "Click a subagent in a chat, in its side panel or on its call, to read it here and message it.");
        let body = Node::new("Slot").prop("name", "body").child(sidebar_header(c, tab)).child(idle);
        return Node::new("Page").prop("flush", true).on_text_scale(crate::prefs::step_text_size).child(body);
    }
    let header = if tab.sidebar { sidebar_header(c, tab) } else { header(c, tab) };
    // A picture clicked in the subagent's conversation opens over its pane, as it does over the chat.
    let body = Node::new("Slot").prop("name", "body").child(header).child(conversation(c, tab)).child(composer(c, tab)).maybe(crate::pictures_view::dialog_of(c));
    // The right-click menu (Copy, Copy link, Copy code) opens over the pane as it does over the chat.
    let body = body.maybe(crate::mods_view::menu(c));
    Node::new("Page").prop("flush", true).on_text_scale(crate::prefs::step_text_size).child(body)
}

/// The status dot before its name, as the chat's header has it: turning while it works.
fn dot(tab: &Tab) -> Node {
    Node::new("Dot").prop("state", if tab.state["running"] == true { "working" } else { "idle" })
}

/// How the subagent stands once it doesn't work, as a muted line: done in how long, or not running with its chat closed. While
/// it works the dot says so, and the conversation's last line counts.
fn status(tab: &Tab) -> Option<Node> {
    let state = &tab.state;
    match (state["running"].as_bool(), state["took"].as_u64()) {
        (Some(true), _) => None,
        (Some(false), Some(took)) => Some(muted(format!("Done · {}", view::took(took)))),
        (Some(false), None) => Some(muted("Done")),
        // Only the chat's Claude Code runs it, so with the chat closed it doesn't run.
        (None, _) if tab.chat_open == Some(false) => Some(muted("Not running")),
        (None, _) => None,
    }
}

/// The sidebar's header: the subagent's name with the button that pops it out into a tab, and under them its model, its chat
/// and how it stands. No way back to the chat, which is beside it: a button for that did nothing you could see.
fn sidebar_header(c: &Chat, tab: &Tab) -> Node {
    let idle = tab.session.is_empty();
    let name = if idle { "Subagent" } else { tab.title.as_str() };
    let pop_out = (!idle).then(|| button("Pop out", "outline", false, subagent_tab::pop_out).prop("size", "sm").prop("title", "Open it as a tab of its own"));
    let title = row()
        .prop("gap", "m")
        .prop("align", "center")
        .maybe((!idle).then(|| dot(tab)))
        .child(Node::new("Icon").prop("name", "claude").prop("size", 14))
        .child(text(name).prop("weight", "strong").prop("truncate", true).prop("grow", true).prop("title", name))
        .maybe(pop_out);
    let facts: Vec<String> = model_of(c, tab).into_iter().chain(tab.state["chat"].as_str().map(|chat| format!("from {}", truncate(chat, 40)))).collect();
    let status = status(tab);
    let facts = (!idle && (!facts.is_empty() || status.is_some())).then(|| {
        let said = facts.join(" · ");
        row()
            .prop("gap", "m")
            .prop("align", "center")
            .child(muted(said.as_str()).prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", said.as_str()))
            .maybe(status.map(|status| status.prop("size", "small")))
    });
    Node::new("Bar").child(stack().prop("gap", "xs").child(title).maybe(facts))
}

/// The subagent's model as its chat last said, else as its own transcript says: a closed chat says nothing.
fn model_of(c: &Chat, tab: &Tab) -> Option<String> {
    tab.state["model"].as_str().map(model_name).or_else(|| c.session.reported_model.as_deref().map(model_name))
}

/// The header of a tab, laid out as the chat's when a docked tab fills it (`dock::header`): the status dot, a breadcrumb of the chat's title, which goes back to it, and the
/// subagent's name, then its model and how long it took.
fn header(c: &Chat, tab: &Tab) -> Node {
    let open = tab.chat_open == Some(true);
    let chat_name = tab.state["chat"].as_str().map_or_else(|| "Chat".to_owned(), |name| truncate(name, 28));
    let crumb = button("", "ghost", false, subagent_tab::back)
        .prop("size", "sm")
        .prop("label", format!("Back to {chat_name}"))
        .prop("disabled", !open)
        .prop("title", if open { "Back to the chat" } else { "The chat this subagent belongs to is closed" })
        .child(row().prop("gap", "s").prop("align", "center").child(icon(24, 2.0, &icons::CHEVRON_LEFT).prop("size", 14)).child(text(chat_name.as_str()).prop("weight", "strong").prop("truncate", true)))
        .key("crumb-chat");
    let here = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(Node::new("Icon").prop("name", "claude").prop("size", 14))
        .child(text(tab.title.as_str()).prop("weight", "strong").prop("truncate", true).prop("title", tab.title.as_str()))
        .key("crumb-subagent");
    let title = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("grow", true)
        .child(dot(tab))
        .child(crumb)
        .child(icon(24, 2.0, &icons::CHEVRON_RIGHT).prop("size", 14).prop("tone", "muted"))
        .child(here);
    let facts = row()
        .prop("gap", "m")
        .prop("align", "center")
        .maybe(model_of(c, tab).map(|model| muted(model).prop("size", "small")))
        .maybe(status(tab).map(|status| status.prop("size", "small")));
    // Not the slim bar, which is for a pane header's buttons: words at its end pressed against the window's edge, and the
    // conversation's first message against the bar.
    Node::new("Bar").child(row().prop("gap", "m").prop("align", "center").child(title).child(facts))
}

/// The subagent's conversation, newest at the foot and kept there while you read the end, built from the newest back until
/// the page's budget is spent.
fn conversation(c: &Chat, tab: &Tab) -> Node {
    // A right-click on a message, a link or a code block opens the chat's menu: Copy, Copy link, Copy code.
    let column = stack().prop("gap", "l").prop("maxWidth", view::COLUMN).on("onContextMenu", |payload| crate::mods_view::open_menu(payload));
    // The rows its conversation's entries are, newest first.
    let walk = c.session.walk();
    if walk.end == 0 && tab.sent.is_empty() {
        let body = match (&tab.error, tab.heard.loaded) {
            (_, false) => loading(),
            (Some(why), true) => notice("danger", format!("Couldn't read this subagent's conversation: {why}")),
            (None, true) => empty("Nothing yet", "What the subagent says and does shows here as it works."),
        };
        return Node::new("Scroll").child(column.child(body));
    }
    let (mut blocks, mut spent, mut cut) = (Vec::new(), 0, false);
    let mut end = walk.end;
    while let Some(mut start) = walk.before(end) {
        // Its calls and the thoughts between them are one line, as in the chat.
        while view::joins(c, start)
            && let Some(before) = walk.before(start).filter(|before| view::joins(c, *before))
        {
            start = before;
        }
        let block = match c.session.row_at(start) {
            _ if view::joins(c, start) => view::joined(c, &walk, start, end, false),
            // Its replies, the report it hands back the last of them, are this page's own items, which a Copy button names.
            Some(Row::Reply(said)) => Some(crate::status_view::reply(start, said, c).key(start.to_string())),
            // Its messages aren't the chat's, so they have no rewind.
            Some(row) => view::item_node(start, row, c, false),
            None => None,
        };
        end = start;
        let Some(block) = block else { continue };
        spent += block.count();
        if spent > view::BUDGET && !blocks.is_empty() {
            cut = true;
            break;
        }
        blocks.push(block);
    }
    blocks.reverse();
    let earlier = cut.then(|| muted("Earlier steps aren't shown here.").prop("size", "small").key("earlier"));
    let working = match (tab.state["running"] == true, tab.state["since"].as_u64()) {
        (true, Some(since)) => Some(text("Working").prop("tone", "muted").prop("shimmer", true).prop("since", since).key("working")),
        (true, None) => Some(text("Working").prop("tone", "muted").prop("shimmer", true).key("working")),
        (false, _) => None,
    };
    // What you sent that the chat hasn't passed on yet, at the end, as yours with a line that says so.
    let on_the_way = tab.sent.iter().enumerate().map(|(n, sent)| {
        let message = view::item_node(n, Row::Message { said: &sent.said, pictures: &sent.pictures }, c, false).unwrap_or_else(stack);
        let note = row().prop("justify", "end").child(muted("On its way").prop("size", "small"));
        stack().prop("gap", "xs").child(message).child(note).key(format!("sent-{n}"))
    });
    let nodes: Vec<Node> = earlier.into_iter().chain(blocks).chain(on_the_way).chain(working).collect();
    Node::new("Scroll").prop("follow", "end").prop("textScale", c.text_scale as f64).child(column.prop("enter", "rise").children(nodes))
}

/// The message box at the foot: Enter has the chat send what you typed. Closed while the chat can't, which
/// it says in place of how a message goes.
fn composer(c: &Chat, tab: &Tab) -> Node {
    let closed = tab.closed();
    let open = closed.is_none();
    let field = Node::new("Textarea")
        .prop("label", "Message")
        .prop("placeholder", format!("Message {}", truncate(&tab.title, 60)))
        .prop("variant", "bare")
        .prop("rows", 2)
        .prop("submitOnEnter", true)
        // A tab you opened takes the keyboard; the sidebar sits beside what you were typing in.
        .prop("autoFocus", !tab.sidebar)
        .prop("value", c.draft.as_str())
        .prop("disabled", !open)
        .on("onChange", |event| chat::with(|c| c.draft = event["value"].as_str().unwrap_or_default().to_owned()))
        .on("onPasteImage", chat::paste_image)
        .on("onKeyDown", |event| {
            if event["key"] == "Enter" {
                subagent_tab::send();
            }
        });
    let typed = !c.draft.trim().is_empty();
    let send = button("", "default", false, subagent_tab::send)
        .prop("size", "icon-sm")
        .prop("round", true)
        .prop("label", "Send")
        .prop("title", "Send (Enter)")
        .prop("disabled", !open || !typed)
        .child(icon(14, 2.0, &[view::SEND]));
    let hint = match closed {
        Some(Some(why)) => text(why).prop("tone", "warn"),
        _ if tab.state["direct"] == true => muted("Goes straight to the subagent, and wakes it if it has finished."),
        _ => muted("Goes through the chat: Claude passes it on, and wakes the subagent if it has finished."),
    };
    let attach = button("", "ghost", false, subagent_tab::attach)
        .prop("size", "icon-sm")
        .prop("round", true)
        .prop("label", "Attach images")
        .prop("title", "Attach images")
        .prop("disabled", !open)
        .child(icon(14, 1.5, &[ATTACH]));
    let controls = row().prop("gap", "s").prop("align", "center").child(attach).child(stack().prop("grow", true).child(hint.prop("size", "small"))).child(send);
    // The pictures pasted or attached, as chips above the text, each with a cross to take it out.
    let pictures = crate::pictures_view::pasted(&c.images, chat::remove_image).map(|pictures| pictures.key("pictures"));
    let note = c.image_note.as_deref().map(|why| notice("warn", why).key("picture-note"));
    let message_box = card().prop("variant", "well").maybe(note).maybe(pictures).child(field.key("field")).child(controls);
    let refused = tab.refused.as_deref().map(|why| notice("danger", why));
    Node::new("Bar").prop("edge", "none").child(stack().prop("gap", "s").prop("maxWidth", view::COLUMN).maybe(refused).child(message_box))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Item;

    /// A subagent at work, its chat open.
    fn at_work(sidebar: bool) -> Tab {
        let state = serde_json::json!({ "chat": "Round the discount", "running": true, "since": 1000, "model": "claude-opus-5-5" });
        Tab { session: "s".into(), title: "Survey the callers".into(), chat_open: Some(true), sidebar, state, ..Tab::default() }
    }

    #[test]
    fn the_sidebar_beside_its_chat_has_no_button_back_to_it() {
        crate::chat::with(|c| {
            let tree = wings_plugin::ui::tree_json(sidebar_header(c, &at_work(true))).to_string();
            assert!(tree.contains("Pop out") && tree.contains("from Round the discount"), "{tree}");
            assert_eq!(tree.matches("\"Button\"").count(), 1, "only Pop out: {tree}");
        });
    }

    #[test]
    fn a_tabs_header_is_a_breadcrumb_back_to_the_chat() {
        crate::chat::with(|c| {
            let shown = wings_plugin::ui::tree_json(header(c, &at_work(false))).to_string();
            assert!(shown.contains("Back to Round the discount") && shown.contains("Survey the callers") && shown.contains("Opus 5.5"), "{shown}");
        });
    }

    #[test]
    fn a_subagent_at_work_says_so_in_words_once() {
        crate::chat::with(|c| {
            c.session.set_rows(vec![Item::Text("Looking.".into())]);
            for sidebar in [false, true] {
                let shown = wings_plugin::ui::tree_json(page(c, &at_work(sidebar))).to_string();
                assert_eq!(shown.matches("\"Working\"").count(), 1, "sidebar {sidebar}: {shown}");
                assert!(shown.contains("\"state\":\"working\""), "and with the dot: {shown}");
            }
            c.session = crate::session::Session::default();
        });
    }

    #[test]
    fn what_you_sent_shows_at_the_end_as_on_its_way() {
        crate::chat::with(|c| {
            crate::subagents::Heard::default().load(&crate::subagents::tests::woken(), &mut c.session, &mut Vec::new());
            let tab = Tab { session: "s".into(), sent: vec![crate::subagents::Sent::new("Also check the tests.")], ..Tab::default() };
            let shown = wings_plugin::ui::tree_json(page(c, &tab)).to_string();
            c.session = crate::session::Session::default();
            let (said, note, reply) = (shown.find("Also check the tests."), shown.find("On its way"), shown.find("Starting with the helper."));
            assert!(matches!((reply, said, note), (Some(reply), Some(said), Some(note)) if reply < said && said < note), "after the conversation, with its note: {shown}");
        });
    }

    #[test]
    fn what_you_sent_with_a_picture_shows_the_picture_with_it() {
        crate::chat::with(|c| {
            let sent = crate::subagents::Sent { said: "Look at this.".into(), told: "Look at this.\n\nImage attached: /tmp/a.png".into(), pictures: vec!["p0123456789abcdef".into()], images: Vec::new() };
            let tab = Tab { session: "s".into(), sent: vec![sent], ..Tab::default() };
            let shown = wings_plugin::ui::tree_json(page(c, &tab)).to_string();
            assert!(shown.contains("p0123456789abcdef") && shown.contains("Look at this.") && !shown.contains("/tmp/a.png"), "{shown}");
        });
    }

    #[test]
    fn the_whole_report_a_subagent_hands_back_reaches_its_page_with_a_copy_button() {
        crate::chat::with(|c| {
            crate::subagents::Heard::default().load(&crate::subagents::tests::woken(), &mut c.session, &mut Vec::new());
            let shown = wings_plugin::ui::tree_json(page(c, &Tab { session: "s".into(), ..Tab::default() })).to_string();
            c.session = crate::session::Session::default();
            // Each block of its Markdown, to its last words, which a call's one-line summary cut off.
            for said in ["\"Done\"", "The four sections of the side panel now scroll inside themselves, each up to 240 points tall, and show all their rows.", "\"Left\"", "The render at 640 points still needs a look. Nothing else is left."] {
                assert!(shown.contains(said), "{said} in {shown}");
            }
            assert!(shown.contains("Copy this reply"), "{shown}");
        });
    }

    #[test]
    fn its_calls_and_the_thoughts_between_them_are_one_line_as_in_the_chat() {
        use crate::session::{Detail, Tool};
        let call = |id: &str| Tool { id: id.into(), name: "Bash".into(), summary: "ls".into(), output: Some(("a".into(), false)), detail: Detail::Command("ls".into()), input: Default::default(), images: Vec::new() };
        crate::chat::with(|c| {
            c.session.set_rows(vec![Item::Tool(call("a")), Item::Thought("Next".into(), 1500), Item::Tool(call("b")), Item::Thought("Then".into(), 1500), Item::Tool(call("c"))]);
            let shown = wings_plugin::ui::tree_json(page(c, &Tab { session: "s".into(), ..Tab::default() })).to_string();
            c.session = crate::session::Session::default();
            assert!(shown.contains("Ran 3 commands · thought for 3s"), "{shown}");
            assert!(!shown.contains("Thought for"), "a thought line split the run: {shown}");
        });
    }

    #[test]
    fn a_tab_whose_chat_is_closed_names_the_model_its_transcript_says() {
        crate::chat::with(|c| {
            c.session.reported_model = Some("claude-haiku-5-5".into());
            assert_eq!(model_of(c, &Tab::default()).as_deref(), Some("Haiku 5.5"));
            let told = Tab { state: serde_json::json!({ "model": "claude-opus-5-5" }), ..Tab::default() };
            assert_eq!(model_of(c, &told).as_deref(), Some("Opus 5.5"), "what the chat says comes first");
        });
    }

    #[test]
    fn a_picture_that_cant_be_sent_says_why_in_its_message_box() {
        crate::chat::with(|c| {
            c.image_note = Some("The pasted picture couldn't be read".into());
            let tree = wings_plugin::ui::tree_json(page(c, &Tab { session: "s".into(), ..Tab::default() })).to_string();
            c.image_note = None;
            assert!(tree.contains("The pasted picture couldn't be read"), "{tree}");
        });
    }

    #[test]
    fn a_picture_clicked_in_the_subagents_pane_opens_over_it() {
        crate::chat::with(|c| {
            c.picture = Some("pic-1".into());
            let tree = wings_plugin::ui::tree_json(page(c, &Tab { session: "s".into(), ..Tab::default() })).to_string();
            c.picture = None;
            assert!(tree.contains("\"Dialog\"") && tree.contains("\"src\":\"pic-1\",\"zoom\":true"), "{tree}");
        });
    }

    #[test]
    fn a_right_click_in_the_subagents_pane_opens_the_copy_menu() {
        crate::chat::with(|c| {
            c.session.mods.menu = Some(serde_json::json!({ "x": 10, "y": 20, "selection": { "text": "some words" } }));
            let tree = wings_plugin::ui::tree_json(page(c, &Tab { session: "s".into(), ..Tab::default() })).to_string();
            c.session.mods.menu = None;
            assert!(tree.contains("\"PopupMenu\"") && tree.contains("\"Copy\"") && tree.contains("onContextMenu"), "{tree}");
        });
    }
}

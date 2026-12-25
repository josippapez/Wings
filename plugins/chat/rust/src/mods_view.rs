//! What Claude Code's mods show in the chat (`mods.rs`): over the message box the band a plugin draws above the prompt,
//! each plugin's status line and its toasts; under it what mods add to the hint line and the mode labels; in the side
//! panel each pane a plugin opened, under its title. A mod's tree of elements (`Box`, `Text`, `Button`, `Link`, `Code`,
//! `Markdown`, `Input`, `Select`) becomes the chat's own rows, texts, buttons and fields, and a press, a submit or a pick
//! goes back to Claude Code. What runs a plugin's own code (`Client`) shows as a line that says it is Claude Code's.

use std::collections::HashMap;

use serde_json::Value;
use wings_plugin::{
    host,
    markdown::{highlighted_code, markdown},
    ui::{Node, badge, button, card, chips, list, list_button, list_row, muted, row, select, stack, text, text_input},
};

use std::cell::RefCell;

use serde_json::json;

use crate::{
    chat::{self, Chat},
    mods::{self, BAND, CLAUDES, GROUP, HINT, MENU, MODES, PLACED, QUESTION, RESULT, SPINNER, USE, YOURS},
    session::{Item, Row, Tool},
};

thread_local! {
    /// The edit of each field of a mod, by its draft's key, that is to be told Claude Code once you pause: a number from `TYPED`.
    static TYPING: RefCell<HashMap<String, u32>> = RefCell::new(HashMap::new());
    static TYPED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// The tool rows the page drew in its last build, by key, with whether each call had ended, to ask the mods for.
    static SEEN: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) };
}

/// Where a tree is drawn: the instance its presses and fields go back to, and what you typed in its fields.
struct At<'a> {
    instance: &'a str,
    drafts: &'a HashMap<String, String>,
}

/// The most nodes one mod's tree makes in the conversation: the page's budget is the conversation's.
const MOST: usize = 300;

/// The most a pane makes, which has a sidebar page of its own: the Feedback pane's inbox of 97 entries is 763 elements.
const PANE_MOST: usize = 2_000;

/// The most characters of a pane's tree the chat hands the sidebar, under the 1 MB Wings takes from page to page
/// (since 0.2.66): the Feedback pane's 110 KB tree was over the 64 KB it took before, which left the sidebar on its
/// loading mark for good.
const SENT: usize = 900_000;

/// `tree` cut to what the sidebar can be told and draws: its first `PANE_MOST` elements, fewer where those are still over
/// `SENT` characters.
pub fn fit(tree: &Value) -> Value {
    let mut most = PANE_MOST;
    loop {
        let cut = cut(tree, most, &mut 0);
        if most <= 1 || cut.to_string().encode_utf16().count() <= SENT {
            return cut;
        }
        most /= 2;
    }
}

/// `el` without the elements after the first `most`, counted as `node` goes down a tree, `seen` of them so far.
fn cut(el: &Value, most: usize, seen: &mut usize) -> Value {
    let Value::Object(fields) = el else {
        return el.clone();
    };
    *seen += 1;
    let mut fields = fields.clone();
    let mut keep = |list: &mut Value| {
        if let Value::Array(children) = list {
            let mut kept = Vec::with_capacity(children.len());
            for child in children.iter() {
                if !child.is_object() || *seen < most {
                    kept.push(cut(child, most, seen));
                }
            }
            *children = kept;
        }
    };
    if let Some(children) = fields.get_mut("children") {
        keep(children);
    }
    if let Some(children) = fields.get_mut("props").and_then(|props| props.get_mut("children")) {
        keep(children);
    }
    Value::Object(fields)
}

/// How many characters of the plugins' status the header spells out, about 240 points: the rest is in its hover. The text
/// stands in the row on its own: in a box at most 240 points wide it took all 240 beside a shorter line, while the header
/// was measured with the line's own width, so the strip's last button ran under the next one.
const STATUS_SHOWN: usize = 40;

/// The plugins' status lines, as one quiet line in the header with all of them on hover. Over the message box they sat
/// where you type. In a header short of room (`icon`) a plug says they are there, and its hover says what. None with none.
pub fn status_chip(c: &Chat, icon: bool) -> Option<Node> {
    let status: Vec<String> = c.session.mods.status.iter().map(|(plugin, said)| format!("{plugin} · {said}")).collect();
    if status.is_empty() {
        return None;
    }
    let chip = match icon {
        true => Node::new("Badge").prop("variant", "ghost").child(wings_plugin::ui::icon(24, 2.0, &crate::tool_pictures::PLUG).prop("size", 14).prop("tone", "muted")).prop("title", status.join("\n")),
        false => muted(crate::notices::cut(&status.join("   "), STATUS_SHOWN)).prop("size", "small").prop("truncate", true).prop("title", status.join("\n")),
    };
    Some(chip.key("mods-status"))
}

/// The band and the toasts, over the message box. None with nothing to show.
pub fn above_prompt(c: &Chat) -> Option<Node> {
    let mods = &c.session.mods;
    let now = host::now() as u64;
    let band = mods.trees.get(BAND).and_then(|tree| drawn(tree, &At { instance: BAND, drafts: &mods.drafts }));
    let toasts = mods.toasts.iter().filter(|toast| toast.until > now).map(|toast| {
        // A toast often starts with its plugin's name already.
        let said = if toast.text.starts_with(&toast.plugin) { toast.text.clone() } else { format!("{}: {}", toast.plugin, toast.text) };
        text(said).prop("size", "small").prop("tone", "info")
    });
    let lines: Vec<Node> = band.into_iter().chain(toasts).collect();
    (!lines.is_empty()).then(|| stack().prop("gap", "xs").children(lines).key("mods"))
}

/// What mods add to the hint line under the message box and to its mode labels, in one quiet line under it.
pub fn under_prompt(c: &Chat) -> Option<Node> {
    let mods = &c.session.mods;
    let said = |instance: &str, keys: &[&str]| -> Vec<String> {
        let props = mods.props.get(instance);
        keys.iter().filter_map(|key| props?[*key].as_str().map(str::trim).filter(|said| !said.is_empty()).map(str::to_owned)).collect()
    };
    let hint = said(HINT, &["hint", "tail"]).join(" · ");
    let modes: Vec<&str> = mods.props.get(MODES).and_then(|props| props["modes"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
    if hint.is_empty() && modes.is_empty() {
        return None;
    }
    Some(
        row()
            .prop("gap", "s")
            .child(muted(hint).prop("size", "small").prop("grow", true).prop("truncate", true))
            .maybe((!modes.is_empty()).then(|| muted(modes.join(" & ")).prop("size", "small")))
            .key("mods-under"),
    )
}

/// A tool call's row as a mod draws it, in place of `head`, the chat's own; `head` where none does. The row is asked for
/// once the page is built (`ask_rows`), and again when the call ends.
pub fn tool_head(c: &Chat, tool: &Tool, head: Node) -> Node {
    let ended = tool.output.is_some();
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        seen.push((format!("{USE}{}", tool.id), ended));
        if ended {
            seen.push((format!("{RESULT}{}", tool.id), true));
        }
    });
    let key = format!("{USE}{}", tool.id);
    let mods = &c.session.mods;
    mods.trees.get(&key).and_then(|tree| drawn(&unpressed(tree), &At { instance: &key, drafts: &mods.drafts })).unwrap_or(head)
}

/// A mod's row of a call with its buttons as the words they hold. The chat's row opens the call with a click (`view::step`):
/// a mod's button inside it took that click and told the mod, whose open row is Claude Code's own (`engine`), which the chat
/// doesn't draw, so the click opened nothing.
fn unpressed(el: &Value) -> Value {
    let Value::Object(fields) = el else {
        return el.clone();
    };
    let mut fields = fields.clone();
    if fields.get("type").and_then(Value::as_str) == Some("Button") {
        fields.insert("type".into(), json!("Box"));
        fields.remove("press");
        // A `label` prop is the words, when it holds none.
        if let Some(label) = fields.get("props").and_then(|props| props["label"].as_str()).map(str::to_owned) {
            if flat(if fields["children"].is_null() { &fields["props"]["children"] } else { &fields["children"] }).is_empty() {
                fields.insert("children".into(), json!([label]));
            }
        }
    }
    if let Some(Value::Array(children)) = fields.get_mut("children") {
        *children = children.iter().map(unpressed).collect();
    }
    if let Some(Value::Array(children)) = fields.get_mut("props").and_then(|props| props.get_mut("children")) {
        *children = children.iter().map(unpressed).collect();
    }
    Value::Object(fields)
}

/// What a mod draws under a tool call's row for its result, when one does.
pub fn tool_result(c: &Chat, tool: &Tool) -> Option<Node> {
    let key = format!("{RESULT}{}", tool.id);
    let mods = &c.session.mods;
    // A mod that hides the result until its own row is opened answers an empty `Box`: nothing to put in the chat's column.
    let tree = mods.trees.get(&key).filter(|tree| tree["type"] != "Box" || !(flat(&tree["children"]).is_empty() && flat(&tree["props"]["children"]).is_empty()))?;
    drawn(tree, &At { instance: &key, drafts: &mods.drafts })
}

/// The most messages asked of the mods at a time, the newest the page drew: a long session's whole history would be a
/// request each.
const MESSAGES_ASKED: usize = 40;

/// The key a message is asked for under: its place and a hash of its text.
fn message_key(prefix: &str, at: usize, said: &str) -> String {
    let hash = said.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("{prefix}{at}:{hash:x}")
}

/// What mods made of a message the page draws: a tree of their own in its place, or its text reworded. Asked for once
/// the page is built (`ask_rows`).
pub fn message(c: &Chat, at: usize, row: &Row) -> (Option<Node>, Option<String>) {
    let (prefix, said) = match row {
        Row::Message { said, pictures: [] } => (YOURS, *said),
        Row::Reply(said) => (CLAUDES, *said),
        _ => return (None, None),
    };
    let key = message_key(prefix, at, said);
    SEEN.with(|seen| seen.borrow_mut().push((key.clone(), true)));
    let mods = &c.session.mods;
    let tree = mods.trees.get(&key).and_then(|tree| drawn(tree, &At { instance: &key, drafts: &mods.drafts }));
    // A rewording of a text cut short for the mod would cut the message.
    let reworded = mods.props.get(&key).and_then(|props| props["text"].as_str()).filter(|_| said.len() <= mods::KEPT).map(str::to_owned);
    (tree, reworded)
}

/// The chat's palette from a mod's look: its dark colours, as Wings is dark, by the design system's names Claude Code
/// Desktop paints them under, and its still backdrop as the page's ground. None without a look, or one for light alone.
pub fn palette(c: &Chat) -> Option<Value> {
    let theme = c.session.mods.theme.as_ref()?;
    let dark = theme["colors"]["inputs"]["dark"].as_object()?;
    let hex = |value: &Value| value.as_str().filter(|hex| hex.len() == 7 && hex.starts_with('#')).map(str::to_owned);
    // The surfaces and text are its grays: `surface-0` the darkest, `text-primary` the lightest. A role's text tone on
    // dark is its light shade.
    const ROLES: [(&str, &str); 10] = [
        ("base", "gray-900"),
        ("page", "gray-900"),
        ("dialog", "gray-830"),
        ("popover", "gray-800"),
        ("text", "gray-50"),
        ("muted", "gray-400"),
        ("info", "role-accent-250"),
        ("danger", "role-danger-250"),
        ("done", "role-success-250"),
        ("working", "role-warning-250"),
    ];
    let mut palette = serde_json::Map::new();
    for (role, token) in ROLES {
        if let Some(color) = dark.get(token).and_then(hex) {
            palette.insert(role.to_owned(), json!(color));
        }
    }
    // A ground's colour is a hex or a surface's name. A gradient lies from its first stop to its last.
    let named = |value: &Value| -> Option<String> {
        let name = value.as_str().or_else(|| value["color"].as_str())?;
        let token = match name {
            "surface-0" => "gray-900",
            "surface-1" => "gray-850",
            "surface-2" => "gray-830",
            "surface-3" => "gray-800",
            _ => return hex(&json!(name)),
        };
        dark.get(token).and_then(hex)
    };
    let backdrop = &theme["backdrop"];
    let ground = match (&backdrop["color"], backdrop["gradient"]["stops"].as_array()) {
        (color, _) if !color.is_null() => named(color).map(|color| json!({ "from": color, "to": color })),
        (_, Some(stops)) if backdrop["gradient"]["shape"] != "radial" => {
            let (from, to) = (named(stops.first()?)?, named(stops.last()?)?);
            Some(json!({ "from": from, "to": to, "angle": backdrop["gradient"]["angle"].as_f64().unwrap_or(180.0) }))
        }
        _ => None,
    };
    if let Some(ground) = ground {
        palette.insert("ground".to_owned(), ground);
    }
    (!palette.is_empty()).then_some(Value::Object(palette))
}

/// The rows mods placed after the messages in items `start..end`, which make `node`: below it, and above it for the rows
/// placed at the conversation's start, with the block that starts it.
pub fn placed_after(c: &Chat, start: usize, end: usize, node: Node) -> Node {
    let mods = &c.session.mods;
    if mods.placed.is_empty() {
        return node;
    }
    let items = c.session.walk().end;
    let item_of = |uuid: &str| c.session.prompts.iter().find(|prompt| prompt.uuid == uuid).map(|prompt| prompt.at).filter(|at| *at < items).or_else(|| mods.item_of(uuid, items));
    let (mut first, mut last) = (Vec::new(), Vec::new());
    for row in &mods.placed {
        let key = format!("{PLACED}{}", row.request);
        let drawn = || {
            SEEN.with(|seen| seen.borrow_mut().push((key.clone(), true)));
            mods.trees.get(&key).and_then(|tree| drawn(tree, &At { instance: &key, drafts: &mods.drafts })).map(|row| row.key(key.clone()))
        };
        match row.after.as_deref().map(item_of) {
            None if start == 0 => first.extend(drawn()),
            Some(Some(at)) if (start..end).contains(&at) => last.extend(drawn()),
            _ => {}
        }
    }
    if first.is_empty() && last.is_empty() {
        return node;
    }
    stack().prop("gap", "s").children(first).child(node).children(last).key(format!("placed-{}", c.row_key(start)))
}

/// What mods add above Claude's question: the elements of their tree for the dialog, which holds Claude Code's own
/// question once, drawn here as the chat's card.
pub fn question(c: &Chat, request: &str) -> Option<Node> {
    let key = format!("{QUESTION}{request}");
    SEEN.with(|seen| seen.borrow_mut().push((key.clone(), true)));
    let mods = &c.session.mods;
    drawn(mods.trees.get(&key)?, &At { instance: &key, drafts: &mods.drafts })
}

/// What a mod draws for a folded run of tool calls in place of its count line ("Ran 2 commands"), when one does.
pub fn group(c: &Chat, first: usize, tools: &[&Tool]) -> Option<Node> {
    let key = format!("{GROUP}{first}:{}", tools.len());
    let ended = tools.iter().all(|tool| tool.output.is_some());
    SEEN.with(|seen| seen.borrow_mut().push((key.clone(), ended)));
    let mods = &c.session.mods;
    drawn(mods.trees.get(&key)?, &At { instance: &key, drafts: &mods.drafts })
}

/// What a mod made of the line under the conversation while Claude works: a tree of its own, or the words it shows.
pub fn spinner(c: &Chat) -> (Option<Node>, Option<String>) {
    let mods = &c.session.mods;
    let tree = mods.trees.get(SPINNER).and_then(|tree| drawn(tree, &At { instance: SPINNER, drafts: &mods.drafts }));
    let said = mods.props.get(SPINNER).map(|props| {
        let word = props["message"].as_str().or(props["word"].as_str()).unwrap_or_default();
        format!("{word}{}", props["suffix"].as_str().unwrap_or_default())
    });
    (tree, said.filter(|said| !said.trim().is_empty()))
}

/// Asks Claude Code for the tool rows and messages the page just drew that it hasn't been asked for, or asked while they
/// ran: of the messages, the newest few.
pub fn ask_rows() {
    let mut seen = SEEN.with(|seen| std::mem::take(&mut *seen.borrow_mut()));
    if seen.is_empty() {
        return;
    }
    let place = |key: &str| key.strip_prefix(YOURS).or(key.strip_prefix(CLAUDES)).and_then(|rest| rest.split(':').next()?.parse::<usize>().ok());
    let mut messages: Vec<usize> = seen.iter().filter_map(|(key, _)| place(key)).collect();
    messages.sort_unstable_by(|a, b| b.cmp(a));
    let oldest = messages.get(MESSAGES_ASKED - 1).copied().unwrap_or(0);
    seen.retain(|(key, _)| place(key).is_none_or(|at| at >= oldest));
    let wanted: Vec<String> = chat::with(|c| seen.into_iter().filter(|(key, ended)| c.session.mods.want_row(key, *ended)).map(|(key, _)| key).collect());
    for key in wanted {
        chat::write(move |c, n| request_for(c, &key, n));
    }
}

/// The request that asks Claude Code to draw `key`: a pane, one of the sites around the message box, or a tool call's
/// row or result with the props Claude Code's own row reads. None for one the chat can't ask for now, as the menu once
/// closed or a call no longer in the conversation.
pub fn request_for(c: &Chat, key: &str, n: u32) -> Option<String> {
    if key == MENU {
        return None;
    }
    if key == SPINNER {
        let mode = if c.session.thinking { "thinking" } else if c.session.last_running_call().is_some() { "tool-use" } else { "responding" };
        let word = if c.doing.0.is_empty() { "Working" } else { c.doing.0.as_str() };
        let props = json!({ "word": word, "message": null, "suffix": "", "mode": mode });
        return Some(mods::render_row(key, "Spinner", key, props, n));
    }
    if let Some(request) = key.strip_prefix(PLACED) {
        // A row a mod placed, asked for as `Placed` under the id Claude Code gave it.
        return c.session.mods.placed.iter().any(|row| row.request == request).then(|| mods::render_row(key, "Placed", request, json!({}), n));
    }
    if let Some(request) = key.strip_prefix(QUESTION) {
        let ask = c.session.items.iter().rev().find_map(|item| match item {
            Item::Ask(ask) if ask.request == request => Some(ask),
            _ => None,
        })?;
        let props = json!({ "tool": ask.tool, "questions": mods::trimmed(&ask.input["questions"]) });
        return Some(mods::render_row(key, "AskUserQuestion", request, props, n));
    }
    if let Some(run) = key.strip_prefix(GROUP) {
        let (first, count) = run.split_once(':')?;
        let (first, count): (usize, usize) = (first.parse().ok()?, count.parse().ok()?);
        let calls: Vec<Value> = c.session.rows_in(first..).filter_map(|(_, row)| match row {
            Row::Call(tool) => Some(tool),
            _ => None,
        }).take(count).map(|tool| {
            let input = c.session.mods.tool_inputs.get(&tool.id).cloned().unwrap_or(json!({}));
            json!({ "tool": tool.name, "input": input, "isRunning": tool.output.is_none(), "isErrored": matches!(tool.output, Some((_, true))), "isInterrupted": false })
        }).collect();
        if calls.len() != count {
            return None;
        }
        let active = calls.iter().any(|call| call["isRunning"] == true);
        let props = json!({ "calls": calls, "isActive": active, "isExpanded": false });
        return Some(mods::render_row(key, "ToolGroup", key, props, n));
    }
    if let Some((component, at)) = key.strip_prefix(YOURS).map(|rest| ("UserMessage", rest)).or_else(|| key.strip_prefix(CLAUDES).map(|rest| ("AssistantMessage", rest))) {
        let at: usize = at.split(':').next()?.parse().ok()?;
        let (Row::Message { said, pictures: [] } | Row::Reply(said)) = c.session.row_at(at)? else {
            return None;
        };
        // The message must still be the one asked for: a rewind puts another at its place.
        if message_key(if component == "UserMessage" { YOURS } else { CLAUDES }, at, said) != key {
            return None;
        }
        let text = mods::trimmed(&json!(said));
        let props = match component {
            "UserMessage" => json!({ "text": text, "origin": { "kind": "human" }, "isExpanded": false }),
            _ => {
                let first = at == 0 || !matches!(c.session.row_at(at - 1), Some(Row::Reply(_) | Row::Call(_) | Row::Thought(..)));
                json!({ "text": text, "isFirstOfReply": first })
            }
        };
        return Some(mods::render_row(key, component, key, props, n));
    }
    let (component, call) = match (key.strip_prefix(USE), key.strip_prefix(RESULT)) {
        (Some(call), _) => ("ToolUse", call),
        (_, Some(call)) => ("ToolResult", call),
        _ => return Some(mods::render(key, n)),
    };
    let tool = c.session.call_by_id(call)?;
    let mods = &c.session.mods;
    let output = mods.tool_results.get(call).cloned().or_else(|| tool.output.as_ref().map(|(said, _)| mods::trimmed(&json!(said))));
    let errored = matches!(tool.output, Some((_, true)));
    let mut props = match component {
        "ToolUse" => json!({ "tool": tool.name, "input": mods.tool_inputs.get(call).cloned().unwrap_or(json!({})), "isRunning": tool.output.is_none(), "isErrored": errored, "isInterrupted": false }),
        _ => json!({ "tool": tool.name, "isErrored": errored }),
    };
    props["output"] = output.unwrap_or(Value::Null);
    if props["output"].is_null() {
        props.as_object_mut()?.remove("output");
    }
    Some(mods::render_row(key, component, call, props, n))
}

/// The chat's answer to Claude Code's request `id`: what the message box holds, or that a plugin's text went into it.
pub fn answer_ask(c: &mut Chat, id: &str, asked: &Value) -> String {
    if asked["subtype"] == "ui_prompt_fill" {
        let text = asked["text"].as_str().unwrap_or_default();
        // The chat doesn't keep the caret: inserted text goes at the end, as appended text does.
        match asked["mode"].as_str() {
            Some("replace") => c.draft = text.to_owned(),
            _ => c.draft.push_str(text),
        }
        return mods::answer(id, json!({ "filled": true }));
    }
    let cursor = c.draft.encode_utf16().count();
    mods::answer(id, json!({ "text": c.draft, "cursor": cursor }))
}

/// Wings says the conversation was right-clicked: at `x`, `y`, on a `link`, a `code` block or a `selection` if one. The
/// menu opens with the chat's own rows, and Claude Code is asked for the rows its mods add.
pub fn open_menu(payload: &Value) {
    let mut on = json!({});
    for part in ["link", "code", "selection"] {
        if payload[part].is_object() {
            on[part] = payload[part].clone();
        }
    }
    let attached = chat::with(|c| {
        c.session.mods.trees.remove(MENU);
        c.session.mods.menu = Some(payload.clone());
        c.session.mods.attached
    });
    if attached {
        chat::write(move |_, n| Some(mods::render_menu(on.clone(), n)));
    }
}

fn close_menu() {
    chat::with(|c| c.session.mods.menu = None);
}

/// The right-click menu, while it is open: copying the selected words, the link or the code under the pointer, and the rows mods add, each a
/// `Button` (its label, with a dim line under it from a dim `Text` inside) or a `Link` to an `https:` address. None when
/// it has no rows.
pub fn menu(c: &Chat) -> Option<Node> {
    let mods = &c.session.mods;
    let at = mods.menu.as_ref()?;
    let mut rows: Vec<Node> = Vec::new();
    if let Some(selected) = at["selection"]["text"].as_str().filter(|text| !text.is_empty()) {
        let copied = selected.to_owned();
        let (quoted, asked) = (selected.to_owned(), selected.to_owned());
        rows.push(button("Copy", "ghost", false, move || copy(&copied)).key("copy-selection"));
        // Both go to the chat's own Claude Code, which a subagent's pane has no part in.
        if c.input.is_some() {
            rows.push(button("Quote", "ghost", false, move || {
                chat::quote(&quoted);
                close_menu();
            }).key("quote-selection"));
            rows.push(button("Side question", "ghost", false, move || {
                chat::side_question(&asked);
                close_menu();
            }).key("side-selection"));
        }
    }
    // A file a reply names: its path, which Wings 0.2.244 and later send.
    if let Some(path) = at["link"]["href"].as_str().filter(|href| wings_plugin::paths::is_absolute(href)) {
        let (shown, copied) = (path.to_owned(), path.to_owned());
        rows.push(button(format!("Show in {}", wings_plugin::paths::file_manager(path)), "ghost", false, move || {
            drop(host::reveal_file(&shown));
            close_menu();
        }).key("reveal-file"));
        rows.push(button("Copy path", "ghost", false, move || copy(&copied)).key("copy-path"));
    } else if let Some(href) = at["link"]["href"].as_str() {
        let (copied, opened) = (href.to_owned(), href.to_owned());
        rows.push(button("Copy link", "ghost", false, move || copy(&copied)).key("copy-link"));
        if href.starts_with("https://") {
            rows.push(button("Open link", "ghost", false, move || {
                host::open_url(&opened);
                close_menu();
            }).key("open-link"));
        }
    }
    if let Some(code) = at["code"]["text"].as_str() {
        let copied = code.to_owned();
        rows.push(button("Copy code", "ghost", false, move || copy(&copied)).key("copy-code"));
    }
    rows.extend(mods.trees.get(MENU).map(menu_rows).unwrap_or_default());
    if rows.is_empty() {
        return None;
    }
    Some(
        Node::new("PopupMenu")
            .prop("x", at["x"].as_f64().unwrap_or_default())
            .prop("y", at["y"].as_f64().unwrap_or_default())
            .on("onClose", |_| close_menu())
            .children(rows)
            .key("context-menu"),
    )
}

fn copy(text: &str) {
    drop(host::copy_text(&text));
    close_menu();
}

/// The rows a menu tree holds: its buttons and its `https:` links, wherever they sit in it.
fn menu_rows(tree: &Value) -> Vec<Node> {
    let mut found = Vec::new();
    collect(tree, &mut found);
    found
        .into_iter()
        .enumerate()
        .filter_map(|(at, el)| {
            let props = &el["props"];
            let children = flat(&el["children"]);
            match el["type"].as_str()? {
                "Button" => {
                    let said: Vec<&Value> = children.iter().copied().filter(|child| child.is_string()).collect();
                    let label = props["label"].as_str().map(str::to_owned).unwrap_or_else(|| words(&said));
                    let under = children.iter().find(|child| child["type"] == "Text" && child["props"]["dimColor"] == true).map(|child| words(&flat(&child["children"])));
                    let (press, key) = (el["press"].clone(), props["key"].as_str().map(str::to_owned));
                    let row = button(label, "ghost", false, move || {
                        let (press, key) = (press.clone(), key.clone());
                        chat::write(move |_, n| mods::press(MENU, &press, key.as_deref(), n));
                        close_menu();
                    });
                    Some(match under {
                        Some(under) => row.prop("description", under),
                        None => row,
                    }.key(format!("mod-{at}")))
                }
                "Link" => {
                    let href = props["href"].as_str().filter(|href| href.starts_with("https://"))?.to_owned();
                    let label = props["label"].as_str().map(str::to_owned).unwrap_or_else(|| Some(words(&children)).filter(|said| !said.is_empty()).unwrap_or_else(|| href.clone()));
                    Some(button(label, "ghost", false, move || {
                        host::open_url(&href);
                        close_menu();
                    }).key(format!("mod-{at}")))
                }
                _ => None,
            }
        })
        .collect()
}

/// The buttons and links in a tree, in order.
fn collect<'a>(el: &'a Value, found: &mut Vec<&'a Value>) {
    match el["type"].as_str() {
        Some("Button" | "Link") => found.push(el),
        _ => flat(&el["children"]).into_iter().for_each(|child| collect(child, found)),
    }
}

/// The panes the plugins opened, as a section of the side panel: a row each, which opens the pane in Wings' sidebar,
/// where it has the room a pane needs. Drawn in the panel itself, the Feedback pane's header and filters were squeezed
/// a word or two a line.
pub fn panes(c: &Chat) -> Vec<Node> {
    let rows: Vec<Node> = c
        .session
        .mods
        .panes
        .iter()
        .map(|pane| {
            let id = pane.id.clone();
            list_button([text(pane.title.as_str()).prop("size", "small").prop("grow", true).prop("truncate", true), muted("Open").prop("size", "small")], move || {
                crate::mod_pane::open(&id)
            })
            .prop("title", format!("Open {} in the sidebar", pane.title))
            .key(format!("pane-{}", pane.id))
        })
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    vec![crate::view::fold(c, "panes", "Panes", rows)]
}

/// A pane's tree as the sidebar page draws it, under a toolbar that already names it: the mod's own first text, when it
/// is that same title, is left out. None for a tree that shows nothing.
pub fn pane_body(instance: &str, title: &str, tree: &Value, drafts: &HashMap<String, String>) -> Option<Node> {
    let mut tree = tree.clone();
    if !is_words(&tree) && first_words(&tree).is_some_and(|said| said.trim() == title.trim()) {
        drop_first_text(&mut tree);
    }
    unpin(&mut tree);
    node(&tree, &At { instance, drafts }, &mut PANE_MOST.clone())
}

/// Takes out of a pane's tree what asks for the room left (`flexGrow`, a `height` of 100%): the sidebar's content flows
/// from the top, and a pane that pinned its buttons to its foot left a hole between them and the rest.
fn unpin(el: &mut Value) {
    match el {
        Value::Array(list) => list.iter_mut().for_each(unpin),
        Value::Object(fields) => {
            if let Some(Value::Object(props)) = fields.get_mut("props") {
                props.remove("flexGrow");
                if props.get("height").is_some_and(|height| height == "100%") {
                    props.remove("height");
                }
            }
            for key in ["children", "props"] {
                if let Some(inner) = fields.get_mut(key) {
                    unpin(inner);
                }
            }
        }
        _ => {}
    }
}

/// Takes the first text out of a tree, wherever it sits, as `first_words` finds it. Says whether it found one.
fn drop_first_text(el: &mut Value) -> bool {
    let list = match el {
        Value::Array(list) => list,
        Value::Object(fields) => {
            let key = if fields.get("children").is_some_and(|children| !children.is_null()) { "children" } else { "props" };
            let holder = if key == "children" { fields.get_mut("children") } else { fields.get_mut("props").and_then(|props| props.get_mut("children")) };
            match holder {
                Some(Value::Array(list)) => list,
                // A lone child: a text's own words are taken with the text by its parent.
                Some(child) if !child.is_string() => return drop_first_text(child),
                _ => return false,
            }
        }
        _ => return false,
    };
    for at in 0..list.len() {
        if list[at].is_string() || matches!(list[at]["type"].as_str(), Some("Text" | "span" | "b")) {
            list.remove(at);
            return true;
        }
        if drop_first_text(&mut list[at]) {
            return true;
        }
    }
    false
}

/// A mod's tree as the chat's nodes, for `at`, whose buttons it presses. None for one that shows nothing.
fn drawn(tree: &Value, at: &At) -> Option<Node> {
    let mut budget = MOST;
    node(tree, at, &mut budget)
}

/// The elements and strings among `children`, as a list may hold them nested.
fn flat(children: &Value) -> Vec<&Value> {
    match children {
        Value::Array(list) => list.iter().flat_map(flat).collect(),
        Value::Null | Value::Bool(_) => Vec::new(),
        one => vec![one],
    }
}

fn node(el: &Value, at: &At, budget: &mut usize) -> Option<Node> {
    let instance = at.instance;
    if *budget == 0 {
        return None;
    }
    *budget -= 1;
    if let Some(said) = el.as_str() {
        return Some(text(said));
    }
    if el.is_number() {
        return Some(text(el.to_string()));
    }
    let props = &el["props"];
    let children = flat(if el["children"].is_null() { &props["children"] } else { &el["children"] });
    let inner = |budget: &mut usize| children.iter().filter_map(|child| node(child, at, budget)).collect::<Vec<Node>>();
    match el["type"].as_str()? {
        "engine" => None,
        // A Progress the engine drew as boxes, as it does for a surface that doesn't name it: a track a fraction high whose
        // one child is as wide as the share done.
        "Box" if props["height"].as_f64().is_some_and(|height| height > 0.0 && height < 1.0) && children.len() == 1 && children[0]["type"] == "Box" => {
            let share = children[0]["props"]["width"].as_str()?.strip_suffix('%')?.parse::<f64>().ok()?;
            Some(meter("Progress", share, None))
        }
        "Progress" => {
            let label = props["label"].as_str().unwrap_or_default();
            let share = props["value"].as_f64().map(|value| value / props["max"].as_f64().filter(|max| *max > 0.0).unwrap_or(1.0) * 100.0);
            let said = props["valueText"].as_str().map(str::to_owned).unwrap_or_else(|| share.map_or_else(|| "Running\u{2026}".to_owned(), |share| format!("{}%", share.clamp(0.0, 100.0).round())));
            let head = row().prop("gap", "s").child(text(label).prop("grow", true)).child(muted(said).prop("size", "small"));
            Some(match share {
                Some(share) => stack().prop("gap", "xs").child(head).child(meter(label, share, tone(props))),
                None => head,
            })
        }
        // Wings draws a picture from shapes it checks, not from SVG markup, so what a mod's `Svg` shows is its description.
        "Svg" => props["alt"].as_str().filter(|alt| !alt.trim().is_empty()).map(|alt| muted(alt).prop("size", "small")),
        "Box" | "div" => {
            let column = props["flexDirection"].as_str().map_or(el["type"] == "div", |direction| direction.starts_with("column"));
            let gap = match props["gap"].as_f64().or(props[if column { "rowGap" } else { "columnGap" }].as_f64()) {
                Some(cells) if cells >= 2.0 => "m",
                Some(cells) if cells >= 1.0 => "s",
                _ => "xs",
            };
            // A row of buttons or boxes wraps onto more lines where it is short of room, as a terminal row is cut at its
            // width: kept on one line, the Feedback pane's header ran its buttons over each other in the side panel.
            if !column && let Some(track) = exclusive_choices(&children, at, budget) {
                return Some(track);
            }
            let words_only = children.iter().all(|child| is_words(child));
            // Buttons carry their own padding, so a row of only buttons sits them close: a gap between them as between
            // words left the Feedback pane's filters one to a line at the sidebar's width.
            let gap = if !column && !children.is_empty() && children.iter().all(|child| child["type"] == "Button") { "xs" } else { gap };
            // A title and a button that is only a sign (a ✕) share a line, the title taking the room left and wrapping in
            // it: wrapped as a row of buttons, the ✕ dropped under the title in a narrow sidebar.
            let with_signs = children.iter().any(|child| is_words(child)) && children.iter().all(|child| is_words(child) || is_sign(child));
            let wraps = !column && (props["flexWrap"] == "wrap" || !(words_only || with_signs));
            let mut boxed = if column { stack() } else { row().prop("wrap", wraps) }.prop("gap", gap);
            if props["alignItems"] == "center" {
                boxed = boxed.prop("align", "center");
            }
            if props["justifyContent"] == "space-between" {
                boxed = boxed.prop("justify", "between");
            }
            let boxed = if column {
                boxed.children(column_children(&children, at, budget))
            } else if wraps {
                boxed.children(inner(budget))
            } else {
                // A row's last text takes the room left and wraps or cuts short in it, as a row of Claude Code's ends
                // in the long part (a title, a result's line), instead of running past the conversation's edge.
                let last = children.iter().rposition(|child| is_words(child));
                let drawn = children.iter().enumerate().filter_map(|(place, child)| {
                    let drawn = node(child, at, budget)?;
                    Some(if Some(place) == last { drawn.prop("grow", true) } else { drawn })
                });
                boxed.children(drawn.collect::<Vec<_>>())
            };
            // A box with a border is a card, as an entry of the Feedback pane is.
            let drawn = if props["borderStyle"].is_string() { card().child(boxed) } else { boxed };
            // `flexGrow` (Ink's `Spacer` too) and a `height` of 100% take the room left, so a pane's buttons can sit at its
            // foot: the teach-back pane put them on top, as it couldn't pin them there.
            let grows = props["flexGrow"].as_f64().is_some_and(|grow| grow > 0.0) || props["height"] == "100%";
            Some(if grows { drawn.prop("grow", true) } else { drawn })
        }
        "Text" | "span" | "b" => {
            let styled = |node: Node| {
                let node = if el["type"] == "b" || props["bold"] == true { node.prop("weight", "strong") } else { node };
                // Ink's `wrap: "truncate-end"` and the like cut a line short where it would wrap.
                let node = if props["wrap"].as_str().is_some_and(|wrap| wrap.starts_with("truncate")) { node.prop("truncate", true) } else { node };
                match tone(props) {
                    Some(tone) => node.prop("tone", tone),
                    None => node,
                }
            };
            if children.iter().all(|child| child.is_string() || child.is_number()) {
                let said: String = children.iter().map(|child| child.as_str().map_or_else(|| child.to_string(), str::to_owned)).collect();
                // A text on a colour of its own is a label, as the Feedback pane's " HIGH ".
                if props["backgroundColor"].is_string() {
                    return Some(badge(said.trim(), tone(&json!({ "color": props["backgroundColor"] }))).prop("size", "sm"));
                }
                return Some(styled(text(said)));
            }
            Some(row().prop("gap", "none").prop("wrap", true).children(inner(budget).into_iter().map(styled)))
        }
        "Button" => {
            let press = el["press"].clone();
            let key = props["key"].as_str().map(str::to_owned);
            let instance = instance.to_owned();
            // A `plain` button is words you press, quiet, as Claude Code draws it: a dimmed one, as the filters not
            // picked in a row of them, in muted words.
            let plain = props["plain"] == true;
            let variant = match props["variant"].as_str() {
                Some("primary") => "default",
                _ if plain => "ghost",
                _ => "outline",
            };
            let pressed = Node::new("Button")
                .prop("variant", variant)
                .prop("size", "sm")
                .on("onClick", move |_| crate::mod_pane::act(crate::mod_pane::act_message(&instance, "press", &press, key.as_deref(), None)));
            let named = props["label"].as_str().map(str::to_owned);
            let label = named.clone().or_else(|| children.iter().all(|child| child.is_string()).then(|| words(&children)));
            let dim = props["dimColor"] == true;
            let pressed = match label {
                // A label of its own wraps onto the lines it needs, as Claude Code wraps it: cut short, Teach-back's
                // answers to a question couldn't be read.
                Some(label) if named.is_some() => pressed.prop("label", label.as_str()).prop("wrap", true).child(if dim { muted(label) } else { text(label) }),
                // Words given as its children are cut short where the column ends: quiet-tools' row of an MCP call,
                // its summary as the button's words, ran on past the conversation and under the side panel.
                Some(label) if dim => pressed.prop("label", label.as_str()).child(muted(label).prop("truncate", true)),
                Some(label) => pressed.prop("label", label.as_str()).child(text(label).prop("truncate", true)),
                // What it holds goes inside it, and it narrows and wraps, or cuts its text short, to fit its column:
                // quiet-tools' row of an MCP call, a button holding the call's whole summary, ran past the
                // conversation's edge.
                None => pressed.prop("label", all_words(&children)).prop("wrap", true).children(inner(budget)),
            };
            // In a row, so it is as wide as its label, as in Claude Code, rather than the whole column.
            Some(row().child(pressed))
        }
        "Link" => {
            let href = props["href"].as_str()?.to_owned();
            let label = props["label"].as_str().map(str::to_owned).unwrap_or_else(|| Some(words(&children)).filter(|said| !said.is_empty()).unwrap_or_else(|| href.clone()));
            Some(text(label).prop("tone", "info").prop("title", href.as_str()).on("onClick", move |_| host::open_url(&href)))
        }
        // A field sends what you typed when you press Enter, as a mod's `onSubmit` hears it.
        "Input" => {
            let key = props["key"].as_str()?.to_owned();
            let draft = format!("{instance}/{key}");
            let typed = at.drafts.get(&draft).cloned().unwrap_or_default();
            let label = props["placeholder"].as_str().unwrap_or(&key).to_owned();
            let (kept, sent, press, instance) = (draft.clone(), draft, el["press"].clone(), instance.to_owned());
            let edit = (kept.clone(), press.clone(), instance.clone(), key.clone());
            let field = text_input(&label, &typed, move |said| {
                chat::with(|c| drop(c.session.mods.drafts.insert(kept.clone(), said)));
                tell_edit(&edit.0, &edit.1, &edit.2, &edit.3);
            })
                .prop("placeholder", label.as_str())
                .on("onKeyDown", move |event| {
                    if event["key"] != "Enter" {
                        return;
                    }
                    // What you typed goes whole with the submit: no edit is still to be told.
                    TYPING.with(|typing| typing.borrow_mut().remove(&sent));
                    let said = chat::with(|c| c.session.mods.drafts.remove(&sent)).unwrap_or_default();
                    crate::mod_pane::act(crate::mod_pane::act_message(&instance, "input", &press, Some(key.as_str()), Some(said.as_str())));
                });
            Some(field)
        }
        "Select" => {
            let key = props["key"].as_str()?.to_owned();
            let options: Vec<(String, String)> = props["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    let value = option["value"].as_str()?.to_owned();
                    let label = option["label"].as_str().unwrap_or(&value).to_owned();
                    Some((value, label))
                })
                .collect();
            let (press, instance) = (el["press"].clone(), instance.to_owned());
            let label = props["label"].as_str().unwrap_or(&key).to_owned();
            Some(select(&label, &options, props["value"].as_str().unwrap_or_default(), move |value| {
                crate::mod_pane::act(crate::mod_pane::act_message(&instance, "select", &press, Some(key.as_str()), Some(value)));
            }))
        }
        "Code" => Some(highlighted_code(props["source"].as_str()?, props["language"].as_str().unwrap_or_default())),
        "Markdown" => {
            let source = props["text"].as_str()?;
            // A mod that answers its links (a `press` on the element) hears them; only the links it names, when it names some.
            let shown = match el["press"]["plugin"].is_string() {
                true => {
                    let (press, instance, key) = (el["press"].clone(), instance.to_owned(), props["key"].as_str().map(str::to_owned));
                    let named: Option<Vec<String>> = props["pressableLinks"].as_array().map(|list| list.iter().filter_map(|href| href.as_str().map(str::to_owned)).collect());
                    let on_link: crate::mods_markdown::OnLink = std::rc::Rc::new(move |href: &str| match named.as_ref().is_none_or(|named| named.iter().any(|named| named == href)) {
                        true => crate::mod_pane::act(crate::mod_pane::act_message(&instance, "link", &press, key.as_deref(), Some(href))),
                        false => host::open_url(href),
                    });
                    crate::mods_markdown::linked(source, &on_link)
                }
                false => markdown(source),
            };
            Some(if props["dimColor"] == true { shown.prop("tone", "muted") } else { shown })
        }
        _ => Some(muted("This part shows only in Claude Code.").prop("size", "small")),
    }
}

/// A button that is a choice among others, as Teach-back's answers are: plain, and not the one primary action.
fn is_choice(el: &Value) -> bool {
    el["type"] == "Button" && el["props"]["plain"] == true && el["props"]["variant"] != "primary"
}

/// A row of two or more plain buttons of which one is not dimmed and the rest are, as the Feedback pane draws what it
/// shows (Open / Resolved / Won't fix / Everything, All / Bug / Idea...): the not dimmed one is the pick, as Claude Code
/// shows a choice in a terminal. They are the app's segmented chips, which keep to one track where a row of ghost buttons,
/// padded wide, left a last one or two alone on a line of their own. Pressing a chip sends that button's press.
fn exclusive_choices(children: &[&Value], at: &At, budget: &mut usize) -> Option<Node> {
    let dimmed = |el: &Value| el["props"]["dimColor"] == true;
    if children.len() < 2 || !children.iter().all(|child| is_choice(child)) || children.iter().filter(|child| !dimmed(child)).count() != 1 {
        return None;
    }
    let labelled: Vec<(String, &Value)> = children
        .iter()
        .map(|el| {
            let kids = flat(if el["children"].is_null() { &el["props"]["children"] } else { &el["children"] });
            let label = el["props"]["label"].as_str().map(str::to_owned).or_else(|| kids.iter().all(|child| is_words(child) && !child.is_object()).then(|| words(&kids)))?;
            Some((label, *el))
        })
        .collect::<Option<_>>()?;
    if *budget < labelled.len() {
        return None;
    }
    *budget -= labelled.len();
    let options: Vec<(String, &str)> = labelled.iter().enumerate().map(|(place, (label, _))| (place.to_string(), label.as_str())).collect();
    let options: Vec<(&str, &str)> = options.iter().map(|(value, label)| (value.as_str(), *label)).collect();
    let picked = children.iter().position(|child| !dimmed(child)).unwrap_or_default().to_string();
    let presses: Vec<(Value, Option<String>)> = labelled.iter().map(|(_, el)| (el["press"].clone(), el["props"]["key"].as_str().map(str::to_owned))).collect();
    let instance = at.instance.to_owned();
    Some(
        chips("Choose what to show", &options, &picked, move |value| {
            if let Some((press, key)) = value.parse::<usize>().ok().and_then(|place| presses.get(place)) {
                crate::mod_pane::act(crate::mod_pane::act_message(&instance, "press", press, key.as_deref(), None));
            }
        })
        .segmented(),
    )
}

/// A button that is only a sign, as a ✕ that dismisses: a label of a character or two.
fn is_sign(el: &Value) -> bool {
    el["type"] == "Button" && el["props"]["label"].as_str().is_some_and(|label| label.chars().count() <= 2)
}

/// The children of a column, drawn: two or more choices in a row become one list of rows, as a sidebar lists what you
/// pick from, each as wide as the column, wrapping its words and tinted under the pointer. A lone one stays a quiet button.
fn column_children(children: &[&Value], at: &At, budget: &mut usize) -> Vec<Node> {
    let mut drawn = Vec::new();
    let mut place = 0;
    while place < children.len() {
        let run = children[place..].iter().take_while(|child| is_choice(child)).count();
        if run >= 2 {
            drawn.push(choices(&children[place..place + run], at, budget));
            place += run;
        } else {
            drawn.extend(node(children[place], at, budget));
            place += 1;
        }
    }
    drawn
}

/// `buttons` as the rows of a list: each its words, or what it holds, in a row that takes the whole column.
fn choices(buttons: &[&Value], at: &At, budget: &mut usize) -> Node {
    let rows = buttons.iter().enumerate().filter_map(|(place, el)| {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let props = &el["props"];
        let children = flat(if el["children"].is_null() { &props["children"] } else { &el["children"] });
        let (press, key, instance) = (el["press"].clone(), props["key"].as_str().map(str::to_owned), at.instance.to_owned());
        let said = if props["dimColor"] == true { muted } else { text };
        let label = props["label"].as_str().map(str::to_owned).or_else(|| children.iter().all(|child| is_words(child) && !child.is_object()).then(|| words(&children)));
        let content = match label {
            Some(label) => vec![said(label).prop("grow", true)],
            None => vec![row().prop("gap", "none").prop("wrap", true).prop("grow", true).children(children.iter().filter_map(|child| node(child, at, budget)))],
        };
        let click = list_button(content, move || crate::mod_pane::act(crate::mod_pane::act_message(&instance, "press", &press, key.as_deref(), None)));
        Some(list_row(props["key"].as_str().map_or_else(|| format!("choice-{place}"), str::to_owned), click))
    });
    list().children(rows)
}

/// A bar `share` percent full, under `label` for a screen reader.
fn meter(label: &str, share: f64, tone: Option<&str>) -> Node {
    let bar = Node::new("Meter").prop("label", label).prop("percent", share.clamp(0.0, 100.0));
    match tone {
        Some(tone) => bar.prop("tone", tone),
        None => bar,
    }
}

/// How long you stop typing in a mod's field before it hears the text, as Claude Code Desktop's `ui_input` of kind
/// `change` carries the field's whole text: each key would be a request and a redraw.
const TYPING_PAUSE: u32 = 300;

/// Starts an edit of the field `draft`: a number that stands for it until the next key.
fn begin_edit(draft: &str) -> u32 {
    let edit = TYPED.with(|typed| {
        typed.set(typed.get().wrapping_add(1));
        typed.get()
    });
    TYPING.with(|typing| typing.borrow_mut().insert(draft.to_owned(), edit));
    edit
}

/// Whether `edit` is still the last of the field `draft`: no key since, and no submit.
fn is_latest(draft: &str, edit: u32) -> bool {
    TYPING.with(|typing| typing.borrow().get(draft) == Some(&edit))
}

/// Tells Claude Code what is in the field `draft` once you pause: only the last edit of a run is sent.
fn tell_edit(draft: &str, press: &Value, instance: &str, key: &str) {
    let edit = begin_edit(draft);
    let (draft, press, instance, key) = (draft.to_owned(), press.clone(), instance.to_owned(), key.to_owned());
    wings_plugin::task::spawn(async move {
        host::sleep(TYPING_PAUSE).await;
        if !is_latest(&draft, edit) {
            return;
        }
        if let Some(said) = chat::with(|c| c.session.mods.drafts.get(&draft).cloned()) {
            crate::mod_pane::act(crate::mod_pane::act_message(&instance, "change", &press, Some(&key), Some(&said)));
        }
    });
}

/// The words of what an element holds.
fn words(children: &[&Value]) -> String {
    children.iter().filter_map(|child| child.as_str()).collect()
}

/// The words of what an element holds, however deep, as a button's name.
fn all_words(children: &[&Value]) -> String {
    children
        .iter()
        .map(|child| match child.as_str() {
            Some(said) => said.to_owned(),
            None if child.is_number() => child.to_string(),
            None => all_words(&flat(if child["children"].is_null() { &child["props"]["children"] } else { &child["children"] })),
        })
        .collect()
}

/// The words of a tree's first text.
fn first_words(el: &Value) -> Option<String> {
    if let Some(said) = el.as_str() {
        return Some(said.to_owned());
    }
    let children = flat(if el["children"].is_null() { &el["props"]["children"] } else { &el["children"] });
    match el["type"].as_str()? {
        "Text" | "span" | "b" => Some(all_words(&children)),
        _ => children.into_iter().find_map(first_words),
    }
}

/// Whether a row's child is words: a string or a text, which wraps in its room, not a box or a button.
fn is_words(child: &Value) -> bool {
    child.is_string() || child.is_number() || matches!(child["type"].as_str(), Some("Text" | "span" | "b"))
}

/// A text's tone from its terminal colours.
fn tone(props: &Value) -> Option<&'static str> {
    if props["dimColor"] == true {
        return Some("muted");
    }
    match props["color"].as_str()?.trim_end_matches("Bright").to_ascii_lowercase().as_str() {
        "green" | "success" => Some("success"),
        "red" | "error" => Some("danger"),
        "yellow" | "warning" => Some("warn"),
        "blue" | "cyan" | "magenta" | "suggestion" => Some("info"),
        "gray" | "grey" | "subtle" => Some("muted"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn at(instance: &str) -> At<'_> {
        static NONE: std::sync::LazyLock<HashMap<String, String>> = std::sync::LazyLock::new(HashMap::new);
        At { instance, drafts: &NONE }
    }

    /// A pane that fills its height with a spacer before its buttons keeps them at its foot: the box that is 100% high and
    /// the one that grows both take the room left.
    #[test]
    fn a_box_that_grows_or_is_full_height_takes_the_room_left() {
        let pane = json!({ "type": "Box", "props": { "flexDirection": "column", "height": "100%" }, "children": [
            { "type": "Text", "children": ["Lesson"] },
            { "type": "Box", "props": { "flexGrow": 1 } },
            { "type": "Box", "props": {}, "children": [{ "type": "Text", "children": ["Next"] }] },
        ] });
        let drawn = wings_plugin::ui::tree_json(node(&pane, &at("x"), &mut 1_000).unwrap());
        assert_eq!(drawn["props"]["grow"], true, "{drawn}");
        assert_eq!(drawn["children"][1]["props"]["grow"], true, "{drawn}");
        assert!(drawn["children"][2]["props"]["grow"].is_null(), "{drawn}");
    }

    #[test]
    fn a_mods_tree_becomes_the_chats_rows_texts_and_buttons() {
        // What the repo-docs plugin draws for its reindex call, and a pane with a button, as Claude Code sends them.
        let row_tree = json!({ "type": "Box", "props": { "marginX": 1, "gap": 1 }, "children": [
            { "type": "Text", "props": { "color": "gray" }, "children": ["●"] },
            { "type": "Text", "props": { "bold": true }, "children": ["Reindex repo docs"] },
            { "type": "Text", "props": { "dimColor": true }, "children": ["embedding changed docs…"] }] });
        let drawn = drawn(&row_tree, &at("x")).unwrap();
        assert_eq!(drawn.count(), 7, "a row of three texts, each with its words");
        let pane = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [
            { "type": "Text", "children": ["Probe pane on ", "desktop"] },
            { "type": "Button", "props": { "key": "ping", "label": "Ping" }, "press": { "plugin": "wings-probe", "handle": 100025600 } },
            { "type": "Client", "props": { "module": "./frame.js" } },
            { "type": "engine", "ref": 2 }] });
        let drawn = super::drawn(&pane, &at("probe")).unwrap();
        // A stack of a text, a button with its label in a row and a line for the frame; Claude Code's own part is left out.
        assert_eq!(drawn.count(), 1 + 2 + 4 + 2);
        assert!(super::drawn(&json!({ "type": "engine", "ref": 0 }), &at("x")).is_none());
        // A tree too big for the page is cut off.
        let many = json!({ "type": "Box", "children": (0..1000).map(|n| json!({ "type": "Text", "children": [n.to_string()] })).collect::<Vec<_>>() });
        assert!(super::drawn(&many, &at("x")).unwrap().count() <= 2 * MOST);
    }

    #[test]
    fn a_mods_rows_fit_their_column() {
        use wings_plugin::ui::tree_json;
        // The Feedback pane's header: a box of a title and two plain buttons, then a count, spread apart.
        let header = json!({ "type": "Box", "props": { "justifyContent": "space-between" }, "children": [
            { "type": "Box", "props": { "gap": 2 }, "children": [
                { "type": "Text", "props": { "bold": true }, "children": ["Feedback"] },
                { "type": "Button", "props": { "key": "scope-toggle", "plain": true, "label": "This project 117 · 247 elsewhere" }, "press": { "plugin": "feedback", "handle": 1 } },
                { "type": "Button", "props": { "key": "filter", "plain": true, "dimColor": true, "label": "Bug 40" }, "press": { "plugin": "feedback", "handle": 2 } }] },
            { "type": "Text", "props": { "dimColor": true }, "children": ["88", " open · ", "11", " high"] }] });
        let drawn = tree_json(super::drawn(&header, &at("feedback")).unwrap());
        // Both rows wrap, and the count keeps its width instead of growing into a column of words.
        assert_eq!((&drawn["props"]["wrap"], &drawn["children"][0]["props"]["wrap"]), (&json!(true), &json!(true)));
        assert!(drawn["children"][1]["props"]["grow"].is_null());
        let [toggle, filter] = [1, 2].map(|at| drawn["children"][0]["children"][at]["children"][0].clone());
        assert_eq!((&toggle["props"]["variant"], &filter["props"]["variant"]), (&json!("ghost"), &json!("ghost")), "plain buttons are quiet");
        assert_eq!((&toggle["children"][0]["props"]["tone"], &filter["children"][0]["props"]["tone"]), (&json!(null), &json!("muted")), "a dimmed one in muted words");
        assert_eq!((&toggle["props"]["wrap"], &filter["props"]["wrap"]), (&json!(true), &json!(true)), "both wrap in a narrow column");
        assert_eq!((&toggle["children"][0]["props"]["truncate"], &filter["children"][0]["props"]["truncate"]), (&json!(null), &json!(null)), "neither is cut short");
        // The Feedback pane's rows of exclusive choices, one picked and the rest dimmed, are one segmented track each, which
        // keeps to a line where padded ghost buttons left "Everything 117" and "Idea 3" alone on theirs.
        let plain = |key: &str, label: &str, dim: bool, handle: u64| json!({ "type": "Button", "props": { "key": key, "plain": true, "dimColor": dim, "label": label }, "press": { "plugin": "feedback", "handle": handle } });
        let filters = json!({ "type": "Box", "props": { "gap": 2, "flexWrap": "wrap" }, "children": [
            plain("show-open", "Open 88", false, 22), plain("show-resolved", "Resolved 22", true, 23), plain("show-wontfix", "Won't fix 7", true, 24), plain("show-all", "Everything 117", true, 25)] });
        let track = tree_json(super::drawn(&filters, &at("feedback")).unwrap());
        assert_eq!((&track["type"], &track["props"]["segmented"], &track["props"]["value"]), (&json!("Chips"), &json!(true), &json!("0")), "{track}");
        assert_eq!(track["props"]["options"].as_array().map(Vec::len), Some(4));
        assert_eq!(track["props"]["options"][3]["label"], "Everything 117");
        // Rows that aren't exclusive choices stay buttons: none dimmed, or every one dimmed.
        let none_dimmed = json!({ "type": "Box", "children": [plain("a", "Reply", false, 1), plain("b", "Close", false, 2)] });
        let all_dimmed = json!({ "type": "Box", "children": [plain("a", "Reply", true, 1), plain("b", "Close", true, 2)] });
        for row in [none_dimmed, all_dimmed] {
            assert!(!tree_json(super::drawn(&row, &at("feedback")).unwrap()).to_string().contains("Chips"));
        }
        // Teach-back's answer to a question, longer than the column: all of it shows.
        let answer = "1. A prescription has at most one Rx PDF, so keying on its id makes the one-to-one link explicit";
        let pick = json!({ "type": "Button", "props": { "key": "pick-2-0", "plain": true, "hotkey": "1", "label": answer }, "press": { "plugin": "teach-back", "handle": 5 } });
        let pressed = tree_json(super::drawn(&pick, &at("teach-back")).unwrap())["children"][0].clone();
        assert_eq!((&pressed["props"]["wrap"], &pressed["children"][0]["props"]["truncate"]), (&json!(true), &json!(null)));
        assert!(pressed["children"][0].to_string().contains(answer), "the whole answer is its text: {pressed}");
        // quiet-tools' row of an MCP call: a button holding a text cut short, which narrows to fit.
        let call = json!({ "type": "Button", "props": { "key": "call-t1", "plain": true }, "press": { "plugin": "quiet-tools", "handle": 3 }, "children": [
            { "type": "Text", "props": { "bold": true, "wrap": "truncate-end" }, "children": ["·", " ", "claude_ai_Figma › create_session Check the updated sidebar menu button"] }] });
        let pressed = tree_json(super::drawn(&call, &at("use:t1")).unwrap())["children"][0].clone();
        assert_eq!((&pressed["props"]["wrap"], &pressed["props"]["label"]), (&json!(true), &json!("· claude_ai_Figma › create_session Check the updated sidebar menu button")));
        assert_eq!(pressed["children"][0]["props"]["truncate"], true, "its text goes inside it, cut short");
        // The same row with its words given as the button's own: cut short too.
        let words = json!({ "type": "Button", "props": { "key": "call-t2", "plain": true }, "press": { "plugin": "quiet-tools", "handle": 4 }, "children": ["· wings › tasks__create Typing # lists the project's issues"] });
        let pressed = tree_json(super::drawn(&words, &at("use:t2")).unwrap())["children"][0].clone();
        assert_eq!((&pressed["props"]["label"], &pressed["children"][0]["props"]["truncate"]), (&json!("· wings › tasks__create Typing # lists the project's issues"), &json!(true)));
        // A row of words alone still ends in the long part, which takes the room left.
        let words = json!({ "type": "Box", "children": [{ "type": "Text", "children": ["●"] }, { "type": "Text", "children": ["Reindex"] }] });
        assert_eq!(tree_json(super::drawn(&words, &at("x")).unwrap())["children"][1]["props"]["grow"], true);
    }

    /// Teach-back's quiz: a lesson's title and a dismiss, a Progress, answers as plain buttons, then Back and Skip.
    fn quiz() -> Value {
        let plain = |key: &str, label: &str| json!({ "type": "Button", "props": { "key": key, "plain": true, "hotkey": "1", "label": label }, "press": { "plugin": "teach-back", "handle": 5 } });
        json!({ "type": "Box", "props": { "flexDirection": "column", "gap": 1 }, "children": [
            { "type": "Box", "props": { "justifyContent": "space-between" }, "children": [
                { "type": "Text", "props": { "bold": true }, "children": ["Keying the PDF cache by prescription"] },
                { "type": "Button", "props": { "key": "back-to-list", "plain": true, "label": "\u{2715}" }, "press": { "plugin": "teach-back", "handle": 3 } }] },
            { "type": "Progress", "props": { "label": "Question 3 of 7 and a label long enough to need a second line in a narrow sidebar", "value": 2, "max": 7 } },
            { "type": "Box", "props": { "flexDirection": "column", "gap": 1 }, "children": [
                { "type": "Markdown", "props": { "text": "Why is the cache keyed on the id?" } },
                plain("pick-0", "1. A prescription has at most one Rx PDF, so keying on its id makes a second upload replace the first"),
                plain("pick-1", "2. File names are not unique across clinics")] },
            { "type": "Box", "props": { "gap": 2 }, "children": [
                plain("prev", "\u{2190} Back"),
                { "type": "Button", "props": { "key": "next", "variant": "primary", "label": "Skip \u{2192}" }, "press": { "plugin": "teach-back", "handle": 6 } }] }] })
    }

    #[test]
    fn a_columns_choices_are_one_list_of_rows_while_a_lone_button_and_the_primary_stay_buttons() {
        use wings_plugin::ui::tree_json;
        let drawn = tree_json(super::drawn(&quiz(), &at("teach-back")).unwrap());
        let choices = &drawn["children"][2]["children"];
        // The question, then the two answers as the rows of one list: each holds all its words, wrapping, and is pressable.
        assert_eq!(choices[1]["type"], "List", "{choices}");
        let rows = choices[1]["children"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["type"], "ListItem");
        assert_eq!(rows[0]["children"][0]["type"], "ListButton");
        assert!(rows[0]["children"][0]["props"]["onClick"].is_string(), "pressing a row presses the mod's button: {}", rows[0]);
        let words = rows[0]["children"][0]["children"][0].clone();
        assert_eq!((words["props"]["grow"].clone(), words["props"]["truncate"].clone()), (json!(true), json!(null)));
        assert!(words.to_string().contains("makes a second upload replace the first"), "{words}");
        // Back and Skip are a row of buttons, not a list: one plain, one primary.
        let foot = &drawn["children"][3];
        assert!(foot.to_string().contains("\"Button\"") && !foot.to_string().contains("ListButton"), "{foot}");
        // A lone plain button in a column stays a quiet button.
        let lone = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [
            { "type": "Button", "props": { "key": "a", "plain": true, "label": "Only one" }, "press": { "plugin": "x", "handle": 1 } }] });
        assert!(!tree_json(super::drawn(&lone, &at("x")).unwrap()).to_string().contains("ListButton"));
    }

    #[test]
    fn a_title_and_its_dismiss_share_a_line_and_a_progress_label_wraps() {
        use wings_plugin::ui::tree_json;
        let drawn = tree_json(super::drawn(&quiz(), &at("teach-back")).unwrap());
        // The dismiss stays beside the title, which takes the room left, instead of wrapping under it.
        let header = &drawn["children"][0];
        assert_eq!(header["props"]["wrap"], json!(false), "{header}");
        assert_eq!(header["children"][0]["props"]["grow"], true);
        // The Progress's label wraps in its room rather than being cut short.
        let label = &drawn["children"][1]["children"][0]["children"][0];
        assert_eq!((&label["props"]["grow"], &label["props"]["truncate"]), (&json!(true), &json!(null)), "{label}");
    }

    #[test]
    fn a_pane_in_the_sidebar_cannot_pin_a_row_to_its_foot() {
        use wings_plugin::ui::tree_json;
        let tree = json!({ "type": "Box", "props": { "flexDirection": "column", "height": "100%" }, "children": [
            { "type": "Text", "children": ["Question"] },
            { "type": "Box", "props": { "flexGrow": 1 } },
            { "type": "Box", "props": { "gap": 2 }, "children": [{ "type": "Text", "children": ["Skip"] }] }] });
        // The column itself and the spacer in it, whether either takes the room left.
        let free = |drawn: Node| {
            let drawn = tree_json(drawn);
            drawn["props"]["grow"] == true || drawn["children"][1]["props"]["grow"] == true
        };
        assert!(free(super::drawn(&tree, &at("p")).unwrap()), "in the chat it takes the room left");
        assert!(!free(pane_body("p", "Other", &tree, &HashMap::new()).unwrap()), "in the sidebar it flows from the top");
    }

    #[test]
    fn a_row_of_buttons_sits_them_close_because_each_has_its_own_padding() {
        use wings_plugin::ui::tree_json;
        let filters = json!({ "type": "Box", "props": { "gap": 2, "flexWrap": "wrap" }, "children": [
            { "type": "Button", "props": { "key": "a", "plain": true, "label": "Open 88" }, "press": { "plugin": "feedback", "handle": 1 } },
            { "type": "Button", "props": { "key": "b", "plain": true, "label": "Resolved 22" }, "press": { "plugin": "feedback", "handle": 2 } }] });
        assert_eq!(tree_json(super::drawn(&filters, &at("feedback")).unwrap())["props"]["gap"], "xs");
        // A row with words in it keeps the gap its mod asked for.
        let header = json!({ "type": "Box", "props": { "gap": 2 }, "children": [
            { "type": "Text", "children": ["Feedback"] },
            { "type": "Button", "props": { "key": "a", "plain": true, "label": "Close" }, "press": { "plugin": "feedback", "handle": 1 } }] });
        assert_eq!(tree_json(super::drawn(&header, &at("feedback")).unwrap())["props"]["gap"], "m");
    }

    #[test]
    fn the_side_panel_lists_a_row_per_pane_and_the_sidebar_draws_it_under_one_title() {
        use wings_plugin::ui::tree_json;
        let tree = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [
            { "type": "Box", "props": { "gap": 2 }, "children": [
                { "type": "Text", "props": { "bold": true }, "children": ["Feedback"] },
                { "type": "Button", "props": { "key": "close-pane", "plain": true, "label": "✕ Close" }, "press": { "plugin": "feedback", "handle": 21 } }] },
            { "type": "Text", "props": { "dimColor": true }, "children": ["88 open"] }] });
        chat::with(|c| {
            c.session.mods.panes = vec![crate::mods::Pane { id: "feedback".into(), title: "Feedback".into(), plugin: "feedback".into() }];
            c.session.mods.trees.insert("feedback".into(), tree.clone());
            let section = tree_json(panes(c).into_iter().next().expect("a section for the pane"));
            // A label and one row that opens it, not the pane's buttons and texts.
            let rows: Vec<&Value> = section["children"].as_array().unwrap().iter().filter(|child| child["type"] == "ListButton" && child["props"]["disabled"] != true).collect();
            assert_eq!(rows.len(), 1);
            assert!(!section.to_string().contains("88 open"), "the pane itself isn't drawn in the panel");
            c.session.mods.panes.clear();
            assert!(panes(c).is_empty());
        });
        // In the sidebar the toolbar names it, so its own "Feedback" goes; the rest stays.
        let body = tree_json(pane_body("feedback", "Feedback", &tree, &HashMap::new()).unwrap()).to_string();
        assert!(!body.contains("\"Feedback\"") && body.contains("Close") && body.contains("88 open"), "{body}");
        // A pane whose first words aren't its title keeps them.
        let other = tree_json(pane_body("feedback", "Inbox", &tree, &HashMap::new()).unwrap()).to_string();
        assert!(other.contains("\"Feedback\""));
    }

    #[test]
    fn a_mods_field_and_dropdown_become_the_chats() {
        // As a probe mod's pane came from Claude Code.
        let pane = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [
            { "type": "Input", "props": { "key": "name", "placeholder": "Name" }, "press": { "plugin": "probe-a", "handle": 41726026 } },
            { "type": "Select", "props": { "key": "pick", "options": [{ "value": "1", "label": "One" }, { "value": "2", "label": "Two" }] }, "press": { "plugin": "probe-a", "handle": 41726027 } }] });
        let drafts = HashMap::from([("form/name".to_owned(), "An".to_owned())]);
        let drawn = super::drawn(&pane, &At { instance: "form", drafts: &drafts }).unwrap();
        assert_eq!(drawn.count(), 3, "a stack of a field and a dropdown, none of them Claude Code's line");
    }

    #[test]
    fn a_menus_rows_are_its_buttons_and_https_links_as_claude_code_sent_them() {
        // What a probe mod answered a right-click on a link with.
        let tree = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": [
            { "type": "Button", "props": { "key": "sum", "label": "Summarize this page" }, "press": { "plugin": "probe-a", "handle": 723257875 },
              "children": [{ "type": "Text", "props": { "dimColor": true }, "children": ["into the message box"] }] },
            { "type": "Link", "props": { "href": "https://example.com/docs", "label": "Docs" } },
            { "type": "Link", "props": { "href": "http://plain.example.com" } }] });
        let rows = menu_rows(&tree);
        assert_eq!(rows.len(), 2, "a button and the https link; a plain http one is left out");
    }

    #[test]
    fn a_right_click_on_selected_words_offers_copy() {
        chat::with(|c| {
            c.session.mods.menu = Some(json!({ "x": 10, "y": 20, "selection": { "text": "picked words" } }));
            assert!(menu(c).is_some(), "Copy for the selection");
            c.session.mods.menu = Some(json!({ "x": 10, "y": 20, "selection": { "text": "" } }));
            assert!(menu(c).is_none(), "nothing selected, nothing to copy");
        });
    }

    /// A right-click on a file a reply names offered only Copy link, of a path no app opens: it shows the file in Finder.
    #[test]
    fn a_right_click_on_a_file_link_shows_it_in_finder_or_copies_its_path() {
        let calls = std::rc::Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        wings_plugin::host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        let file = json!({ "x": 10, "y": 20, "link": { "href": "/work/shop/src/cart.ts", "text": "src/cart.ts" } });
        chat::with(|c| c.session.mods.menu = Some(file));
        let drawn = |c: &crate::chat::Chat| wings_plugin::ui::tree_json(menu(c).expect("a menu")).to_string();
        let shown = chat::with(|c| drawn(c));
        assert!(shown.contains("Show in Finder") && shown.contains("Copy path") && !shown.contains("Copy link"), "{shown}");
        let (tree, handlers) = wings_plugin::ui::export(vec![chat::with(|c| menu(c).unwrap())]);
        let reveal = tree[0]["children"].as_array().unwrap().iter().find(|row| row.to_string().contains("Show in Finder")).expect("the row");
        assert!(handlers.call(reveal["props"]["onClick"].as_str().unwrap(), &json!({})));
        assert!(calls.borrow().iter().any(|(method, params)| method == "revealFile" && params["path"] == "/work/shop/src/cart.ts"), "{:?}", calls.borrow());
        // A web link keeps its own rows.
        chat::with(|c| c.session.mods.menu = Some(json!({ "x": 10, "y": 20, "link": { "href": "https://example.com", "text": "docs" } })));
        let web = chat::with(|c| drawn(c));
        assert!(web.contains("Copy link") && !web.contains("Show in Finder"), "{web}");
    }

    #[test]
    fn a_tool_row_is_asked_for_with_what_claude_codes_own_row_reads() {
        chat::with(|c| {
            c.session.set_rows(vec![Item::Tool(Tool {
                id: "t1".into(),
                name: "Bash".into(),
                summary: "ls".into(),
                output: Some(("a\nb".into(), false)),
                detail: crate::session::Detail::Plain,
                input: Default::default(),
                images: Vec::new(),
            })]);
            c.session.mods.tool_called("t1", &json!({ "command": "ls" }));
            let asked: Value = serde_json::from_str(request_for(c, "use:t1", 4).unwrap().trim()).unwrap();
            assert_eq!(asked["request"]["props"], json!({ "tool": "Bash", "input": { "command": "ls" }, "isRunning": false, "isErrored": false, "isInterrupted": false, "output": "a\nb" }));
            let asked: Value = serde_json::from_str(request_for(c, "result:t1", 5).unwrap().trim()).unwrap();
            assert_eq!((&asked["request"]["component"], &asked["request"]["instance_id"]), (&json!("ToolResult"), &json!("t1")));
            // A call no longer in the conversation isn't asked for.
            assert!(request_for(c, "use:gone", 6).is_none());
        });
    }

    #[test]
    fn a_plugins_fill_goes_into_the_message_box_and_a_read_gets_it() {
        chat::with(|c| {
            c.draft = "Hi ".into();
            let filled: Value = serde_json::from_str(answer_ask(c, "q1", &json!({ "subtype": "ui_prompt_fill", "text": "there", "mode": "insert" })).trim()).unwrap();
            assert_eq!((c.draft.as_str(), &filled["response"]["response"]), ("Hi there", &json!({ "filled": true })));
            answer_ask(c, "q2", &json!({ "subtype": "ui_prompt_fill", "text": "New", "mode": "replace" }));
            let read: Value = serde_json::from_str(answer_ask(c, "q3", &json!({ "subtype": "ui_prompt_read" })).trim()).unwrap();
            assert_eq!(read["response"]["response"], json!({ "text": "New", "cursor": 3 }));
        });
    }

    #[test]
    fn messages_and_the_working_line_are_asked_for_and_take_what_a_mod_made_of_them() {
        chat::with(|c| {
            c.session.set_rows(vec![Item::User("Fix the build".into()), Item::Text("Done.".into())]);
            let yours = message_key(YOURS, 0, "Fix the build");
            let asked: Value = serde_json::from_str(request_for(c, &yours, 1).unwrap().trim()).unwrap();
            assert_eq!((&asked["request"]["component"], &asked["request"]["props"]), (&json!("UserMessage"), &json!({ "text": "Fix the build", "origin": { "kind": "human" }, "isExpanded": false })));
            let claudes = message_key(CLAUDES, 1, "Done.");
            let asked: Value = serde_json::from_str(request_for(c, &claudes, 2).unwrap().trim()).unwrap();
            assert_eq!(asked["request"]["props"], json!({ "text": "Done.", "isFirstOfReply": true }));
            // After a rewind another message stands there: the old key asks for nothing.
            c.session.replace_row(1, Item::Text("Something else".into()));
            assert!(request_for(c, &claudes, 3).is_none());
            // As Claude Code answered a probe mod that reworded Claude's message and drew yours.
            let reworded = message_key(CLAUDES, 1, "Something else");
            c.session.mods.answered(&format!("ui-render-{reworded}-4"), &json!({ "subtype": "success", "response": { "tree": { "type": "engine", "ref": 1 }, "props": { "text": "✨ Something else", "isFirstOfReply": true }, "rewritten": true } }));
            assert_eq!(message(c, 1, &Row::Reply("Something else")).1.as_deref(), Some("✨ Something else"));
            c.session.mods.answered(&format!("ui-render-{yours}-5"), &json!({ "subtype": "success", "response": { "tree": { "type": "Text", "props": { "color": "cyan" }, "children": ["you said: ", "Fix the build"] } } }));
            assert!(message(c, 0, &Row::Message { said: "Fix the build", pictures: &[] }).0.is_some());
            // The working line goes with what the chat says it does, and takes a mod's suffix.
            c.doing = ("Running tests".into(), 0);
            let asked: Value = serde_json::from_str(request_for(c, SPINNER, 6).unwrap().trim()).unwrap();
            assert_eq!(asked["request"]["props"], json!({ "word": "Running tests", "message": null, "suffix": "", "mode": "responding" }));
            c.session.mods.answered("ui-render-spinner-6", &json!({ "subtype": "success", "response": { "tree": { "type": "engine", "ref": 1 }, "props": { "word": "Running tests", "message": null, "suffix": " · 3 tool calls", "mode": "responding" }, "rewritten": true } }));
            assert_eq!(spinner(c).1.as_deref(), Some("Running tests · 3 tool calls"));
        });
    }

    #[test]
    fn a_question_and_a_run_of_calls_are_asked_for_with_claude_codes_props() {
        chat::with(|c| {
            let tool = |id: &str, output: Option<&str>| Item::Tool(Tool { id: id.into(), name: "Bash".into(), summary: String::new(), output: output.map(|said| (said.to_owned(), false)), detail: crate::session::Detail::Plain, input: Default::default(), images: Vec::new() });
            c.session.set_rows(vec![Item::User("Go".into()), tool("t1", Some("ok")), tool("t2", None)]);
            c.session.mods.tool_called("t1", &json!({ "command": "ls" }));
            let asked: Value = serde_json::from_str(request_for(c, "group:1:2", 1).unwrap().trim()).unwrap();
            assert_eq!(asked["request"]["component"], "ToolGroup");
            assert_eq!(asked["request"]["props"]["calls"][0], json!({ "tool": "Bash", "input": { "command": "ls" }, "isRunning": false, "isErrored": false, "isInterrupted": false }));
            assert_eq!(asked["request"]["props"]["isActive"], true);
            // A run that isn't there as it was asked for asks for nothing.
            assert!(request_for(c, "group:1:3", 2).is_none());
            c.session.items.push(Item::Ask(crate::session::Ask {
                request: "r1".into(),
                tool: "AskUserQuestion".into(),
                summary: String::new(),
                detail: String::new(),
                cut_short: false,
                reason: None,
                caution: false,
                suggestions: Vec::new(),
                input: json!({ "questions": [{ "question": "Which?", "options": [{ "label": "A" }] }] }),
                preview: Default::default(),
                asked: 0,
                answer: None,
                helper: None,
                waits: true,
            }));
            let asked: Value = serde_json::from_str(request_for(c, "question:r1", 3).unwrap().trim()).unwrap();
            assert_eq!((&asked["request"]["component"], &asked["request"]["instance_id"]), (&json!("AskUserQuestion"), &json!("r1")));
            assert_eq!(asked["request"]["props"]["questions"][0]["question"], "Which?");
            // What a mod adds above the question, without Claude Code's own part.
            c.session.mods.answered("ui-render-question:r1-3", &json!({ "subtype": "success", "response": { "tree": { "type": "Box", "props": { "flexDirection": "column" }, "children": [{ "type": "Text", "children": ["Pick carefully"] }, { "type": "engine", "ref": 1 }] } } }));
            assert_eq!(question(c, "r1").map(|node| node.count()), Some(3), "a stack of the mod's text");
        });
    }

    #[test]
    fn a_mods_look_paints_the_chat_in_its_dark_colours_on_its_ground() {
        chat::with(|c| {
            assert!(palette(c).is_none(), "no look, the app's colours");
            // As Claude Code answered for a look made with `makeColors`, cut to the colours read here.
            let dark = json!({ "gray-900": "#1f1a15", "gray-850": "#28221b", "gray-830": "#312a22", "gray-800": "#3a3229", "gray-50": "#f0e7d7", "gray-400": "#aca08d", "role-accent-250": "#93b7d9", "role-danger-250": "#e89a92", "role-success-250": "#9cc58a", "role-warning-250": "#f6cf7e" });
            c.session.mods.answered("ui-render-theme-4", &json!({ "subtype": "success", "response": { "tree": { "type": "engine", "ref": 0 }, "props": { "plugin": "paper", "colors": { "v": 1, "label": "Paper", "inputs": { "dark": dark } }, "backdrop": { "gradient": { "stops": ["surface-0", "#000000"], "angle": 90 } } }, "rewritten": false } }));
            let painted = palette(c).unwrap();
            assert_eq!((&painted["page"], &painted["text"], &painted["muted"], &painted["info"]), (&json!("#1f1a15"), &json!("#f0e7d7"), &json!("#aca08d"), &json!("#93b7d9")));
            assert_eq!(painted["ground"], json!({ "from": "#1f1a15", "to": "#000000", "angle": 90.0 }));
            // A look for light alone leaves the dark chat as it is.
            c.session.mods.answered("ui-render-theme-5", &json!({ "subtype": "success", "response": { "props": { "colors": { "v": 1, "label": "Day", "inputs": { "light": { "gray-0": "#ffffff" } } } } } }));
            assert!(palette(c).is_none());
            c.session.mods.theme = None;
        });
    }

    #[test]
    fn colours_read_as_tones() {
        assert_eq!(tone(&json!({ "color": "greenBright" })), Some("success"));
        assert_eq!(tone(&json!({ "color": "red", "dimColor": true })), Some("muted"));
        assert_eq!(tone(&json!({ "color": "#ff8800" })), None);
    }

    /// One entry of the Feedback pane as Claude Code drew it, its long text cut.
    fn feedback_entry(key: &str) -> Value {
        json!({ "type": "Box", "props": { "key": key, "flexDirection": "column", "marginTop": 1, "paddingX": 1, "borderStyle": "round", "borderColor": "gray" }, "children": [
            { "type": "Box", "props": { "gap": 1 }, "children": [
                { "type": "Text", "props": { "backgroundColor": "gray", "color": "black", "bold": true, "weight": "semibold" }, "children": [" LOW "] },
                { "type": "Text", "props": { "color": "yellow", "bold": true, "weight": "semibold" }, "children": ["Pain point"] },
                { "type": "Text", "props": { "dimColor": true }, "children": ["· ", "rtk hook + auto mode"] }] },
            { "type": "Text", "props": { "bold": true, "wrap": "wrap", "weight": "semibold" }, "children": ["rtk PreToolUse rewrite makes auto-mode classifier refuse Bash calls"] },
            { "type": "Text", "props": { "dimColor": true, "wrap": "wrap" }, "children": ["In a subagent under auto mode, several read-only Bash calls (grep/rg piped to head, sed) were refused with \"a hook changed this call's input after auto mode reviewed it\" because the rtk hook rewrote `grep`/`rg` to `rtk grep`/`rtk rg`. Each refusal costs a turn and forces a re-is…".repeat(2)] },
            { "type": "Text", "props": { "dimColor": true }, "children": ["2026-11-20 14:35", " · ", "wings", " · ", key] }] })
    }

    #[test]
    fn a_feedback_inbox_goes_to_the_sidebar_whole_and_only_a_runaway_tree_is_cut() {
        // The Feedback pane with 97 entries was 110 KB, over the 64 KB a page's message could be: the sidebar was never
        // told. It goes whole now.
        let entries: Vec<Value> = (0..97).map(|n| feedback_entry(&format!("{n:08x}"))).collect();
        let tree = json!({ "type": "Box", "props": { "flexDirection": "column", "paddingX": 1 }, "children": entries });
        assert!(tree.to_string().len() > 64_000);
        assert_eq!(fit(&tree), tree);
        // A tree past what a page's message holds keeps its top, and what it leaves out is the end.
        let entries: Vec<Value> = (0..2_000).map(|n| feedback_entry(&format!("{n:08x}"))).collect();
        let huge = json!({ "type": "Box", "props": { "flexDirection": "column" }, "children": entries });
        let fitted = fit(&huge);
        assert!(json!({ "message": fitted }).to_string().encode_utf16().count() < SENT);
        assert_eq!(fitted["children"][0], huge["children"][0]);
        let kept = fitted["children"].as_array().unwrap().len();
        assert!(kept > 10 && kept < 2_000, "{kept}");
    }

    /// The `Placed` row of a probe mod as Claude Code 2.1.329 drew it for a `desktop` client: a field, a bar that is 40
    /// percent full and one that runs, and a Markdown with two links the mod answers.
    fn placed_tree() -> Value {
        let line = include_str!("../../../claude-code/parse/tests/mods_probe.jsonl").lines().map(|line| serde_json::from_str::<Value>(line).unwrap()).find(|line| line["response"]["request_id"].as_str().is_some_and(|id| id.starts_with("ui-render-placed:"))).unwrap();
        line["response"]["response"]["tree"].clone()
    }

    #[test]
    fn a_progress_is_a_bar_and_its_words_whether_claude_code_sent_it_or_drew_it_as_boxes() {
        use wings_plugin::ui::tree_json;
        // As Claude Code drew the probe's `<Progress label="Indexing" value={0.4} valueText="40%" />` for a desktop client,
        // which `draws` doesn't change: a title line over a track and its fill, and for one with no value its words alone.
        let tree = placed_tree();
        let bar = tree_json(drawn(&tree["children"][2], &at("placed:r")).unwrap()).to_string();
        assert!(bar.contains("Indexing") && bar.contains("40%") && bar.contains("\"Meter\"") && bar.contains("\"percent\":40.0"), "{bar}");
        let running = tree_json(drawn(&tree["children"][3], &at("placed:r")).unwrap()).to_string();
        assert!(running.contains("Waiting") && running.contains("Running") && !running.contains("Meter"), "{running}");
        // The element itself, for a surface that names it: its label, its figure, a bar by `max`; none when it has no value.
        let progress = json!({ "type": "Progress", "props": { "label": "Indexing", "value": 3, "max": 4, "color": "green" } });
        let drawn_bar = tree_json(drawn(&progress, &at("x")).unwrap()).to_string();
        assert!(drawn_bar.contains("75%") && drawn_bar.contains("\"percent\":75.0") && drawn_bar.contains("\"tone\":\"success\""), "{drawn_bar}");
        let idle = tree_json(drawn(&json!({ "type": "Progress", "props": { "label": "Waiting" } }), &at("x")).unwrap()).to_string();
        assert!(idle.contains("Running") && !idle.contains("Meter"), "{idle}");
        // A box a few rows high isn't a track.
        let boxes = json!({ "type": "Box", "props": { "height": 3 }, "children": [{ "type": "Box", "props": { "width": "40%" } }] });
        assert!(!drawn(&boxes, &at("x")).map(tree_json).unwrap_or_default().to_string().contains("Meter"));
    }

    #[test]
    fn an_svg_shows_its_description_because_wings_draws_shapes_not_markup() {
        use wings_plugin::ui::tree_json;
        let svg = json!({ "type": "Svg", "props": { "source": "<svg viewBox='0 0 1 1'><circle r='1'/></svg>", "alt": "A circle" } });
        assert!(tree_json(drawn(&svg, &at("x")).unwrap()).to_string().contains("A circle"));
        assert!(drawn(&json!({ "type": "Svg", "props": { "source": "<svg/>", "alt": "" } }), &at("x")).is_none());
    }

    #[test]
    fn a_link_in_a_markdown_the_mod_answers_goes_back_to_claude_code() {
        let tree = placed_tree();
        let markdown = tree["children"][4].clone();
        let calls = std::rc::Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        let (exported, handlers) = wings_plugin::ui::export(vec![drawn(&markdown, &at("placed:r")).unwrap()]);
        let mut clicks = Vec::new();
        fn collect(node: &Value, clicks: &mut Vec<(String, String)>) {
            if let (Some(href), Some(handler)) = (node["props"]["href"].as_str(), node["props"]["onClick"].as_str()) {
                clicks.push((href.to_owned(), handler.to_owned()));
            }
            node["children"].as_array().into_iter().flatten().for_each(|child| collect(child, clicks));
        }
        exported.as_array().unwrap().iter().for_each(|node| collect(node, &mut clicks));
        assert_eq!(clicks.iter().map(|(href, _)| href.as_str()).collect::<Vec<_>>(), ["https://example.com/a", "https://example.org/b"]);
        chat::with(|c| c.input = Some(crate::link::testing::input()));
        assert!(handlers.call(&clicks[0].1, &json!({})));
        wings_plugin::task::block_on(async {});
        let sent: Vec<Value> = crate::link::testing::writes(&calls.borrow()).iter().filter_map(|text| serde_json::from_str(text.trim()).ok()).collect();
        assert_eq!((&sent[0]["request"]["subtype"], &sent[0]["request"]["href"], &sent[0]["request"]["key"]), (&json!("ui_press"), &json!("https://example.com/a"), &json!("md")));
    }

    #[test]
    fn an_edit_is_told_once_the_typing_pauses_and_a_submit_cancels_it() {
        let first = begin_edit("placed:r/q");
        let second = begin_edit("placed:r/q");
        assert!(!is_latest("placed:r/q", first), "a key typed since makes the first stale");
        assert!(is_latest("placed:r/q", second));
        // The submit sends the whole text itself.
        TYPING.with(|typing| typing.borrow_mut().remove("placed:r/q"));
        assert!(!is_latest("placed:r/q", second));
    }

    #[test]
    fn rows_a_mod_placed_follow_the_block_of_their_message_or_head_the_conversation() {
        use wings_plugin::ui::tree_json;
        let probe: Vec<Value> = include_str!("../../../claude-code/parse/tests/mods_probe.jsonl").lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        chat::with(|c| {
            c.session = crate::session::Session::default();
            for line in probe.iter().filter(|line| matches!(line["type"].as_str(), Some("user" | "assistant")) && line["isReplay"] != true) {
                c.session.hear(line);
            }
            c.session.hear(probe.iter().find(|line| line["subtype"] == "ui_placed").unwrap());
            let key = format!("{PLACED}{}", c.session.mods.placed[0].request);
            let answer = format!("ui-render-{key}-1");
            c.session.mods.answered(&answer, &json!({ "subtype": "success", "request_id": answer, "response": { "tree": placed_tree(), "hooked": true } }));
            // Claude's answer is the only item the chat holds of the turn (it makes none of your message): a later item
            // follows it.
            c.session.items.push(crate::session::Item::Divider("later".into()));
            let shown = |c: &Chat, start: usize, end: usize| tree_json(placed_after(c, start, end, text("answer"))).to_string();
            let held = shown(c, 0, 1);
            assert!(held.find("answer") < held.find("placed ") && held.contains("placed "), "the row follows the block that holds its message: {held}");
            assert!(!shown(c, 1, 2).contains("placed "));
            // A row with no message to follow is at the conversation's start.
            c.session.mods.placed[0].after = None;
            let head = shown(c, 0, 1);
            assert!(head.find("placed ").unwrap() < head.find("answer").unwrap(), "{head}");
            assert!(!shown(c, 1, 2).contains("placed "));
            // One that follows a message the chat no longer holds shows nowhere.
            c.session.mods.placed[0].after = Some("gone".into());
            assert!(!shown(c, 0, 1).contains("placed ") && !shown(c, 1, 2).contains("placed "));
            // The row is asked for under its id.
            let asked = request_for(c, &key, 3).unwrap();
            assert!(asked.contains("\"component\":\"Placed\"") && asked.contains(&c.session.mods.placed[0].request));
            assert!(request_for(c, "placed:unknown", 3).is_none());
        });
    }
}

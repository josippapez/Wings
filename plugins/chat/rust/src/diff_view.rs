//! Diffs in the chat: a finished edit's lines and the change a permission card asks you to allow, in one column or side by
//! side. Side by side pairs each run of removed lines with the added lines after it, old on the left and new on the right,
//! each side with its own line numbers, as Wings' diff viewer does. A card with no room for two columns keeps one. The card
//! for a permission asks reads the file from disk first (`fetch`), and has a button that opens the change in the diff viewer.

use serde_json::{Value, json};
use wings_plugin::{
    format::plural,
    host,
    markdown::{diff_band, highlighted_code},
    task,
    ui::{Node, button, card, muted, row, stack},
};

use crate::{
    chat::{self, Chat},
    code_view,
    diff_preview::{self, Group, Kind, Line, Numbers, Peek, Preview},
    edits::relative,
    prefs,
    session::{Diff, Item},
};

/// The most bytes of a file read for a diff. A bigger one is not shown as a diff.
const FILE_BYTES: usize = 2_000_000;

/// How the diffs of this chat are drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub split: bool,
    /// Whether the card offers the choice.
    pub toggle: bool,
}

/// The chat's side panel calls a tab under about 1,100 points narrow, where a 760-point column still holds two sides, so
/// the choice is yours at any width. A sidebar (a subagent's, a pane's, the session's) is too narrow for two sides: one
/// column there, with no choice.
pub fn look(c: &Chat) -> Look {
    if SIDEBAR {
        return Look { split: false, toggle: false };
    }
    Look { split: c.diff_split, toggle: true }
}

const SIDEBAR: bool = cfg!(any(feature = "subagent", feature = "pane"));

/// A finished edit's lines: what the call's input says, with no numbers, as it has no file to count in.
pub fn finished(key: &str, language: &str, diff: &Diff, look: Look) -> Node {
    let lines = diff
        .lines
        .iter()
        .map(|(added, text)| Line { kind: if *added { Kind::Added } else { Kind::Removed }, old: None, new: None, text: text.clone() })
        .collect();
    view(key, language, &[lines], diff.more, look)
}

/// The change an ask waits on, as a diff, when it has one to show whole: a preview that was cut is not one to allow by.
/// An ask whose text was cut still shows its diff: the diff has its own limit (`more`), and holds every line it shows.
pub fn ask_diff<'a>(ask: &'a crate::session::Ask) -> Option<&'a Preview> {
    match &ask.preview {
        Peek::Ready(preview) | Peek::Sent(preview) if preview.more == 0 => Some(preview),
        _ => None,
    }
}

/// The file an ask changes, from the chat's folder (whole outside it), with how many lines go in and out.
fn ask_file(ask: &crate::session::Ask, preview: &Preview, cwd: &str) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("wrap", true)
        .child(ask_path(ask, cwd))
        .maybe(preview.created.then(|| muted("New file").prop("size", "small")))
        .child(crate::edits_view::counts(preview.added, preview.removed))
}

/// The path of the file an ask changes, alone: what heads the field its text is edited in, where the counts of Claude's
/// version would no longer hold.
pub fn ask_path(ask: &crate::session::Ask, cwd: &str) -> Node {
    let path = diff_preview::path_of(&ask.input).unwrap_or_default();
    wings_plugin::ui::text(crate::session::shown(relative(cwd, path), true)).prop("mono", true).prop("size", "small")
}

/// What else the call's input holds than its file and its change, which the card has to say.
pub fn ask_rest(ask: &crate::session::Ask) -> Option<Node> {
    let head = crate::session::ask_head(&ask.tool, &ask.input);
    let path = crate::session::shown(ask.input["file_path"].as_str().unwrap_or_default(), true);
    let rest = head.strip_prefix(&path).unwrap_or(&head).trim();
    (!rest.is_empty()).then(|| wings_plugin::ui::text(rest).prop("mono", true).prop("size", "small"))
}

/// The card's body for an ask with a diff: the diff under its file, and the button that opens it in the diff viewer, which
/// has it only when it was read against the file.
pub fn ask_body(ask: &crate::session::Ask, preview: &Preview, cwd: &str, look: Look) -> Vec<Node> {
    let language = diff_preview::path_of(&ask.input).map_or("", code_view::language_of_path);
    let request = ask.request.clone();
    let diff = view_in(&format!("ask-{}", ask.request), language, &preview.hunks, preview.more, look, false, false, Some(ask_file(ask, preview, cwd)));
    let viewer = matches!(ask.preview, Peek::Ready(_)).then(|| row().child(button("Open in diff viewer", "outline", false, move || open(&request)).prop("size", "sm")));
    ask_rest(ask).into_iter().chain([diff]).chain(viewer).collect()
}

/// `hunks` as a card: unchanged lines plain, removed lines in a red band and added ones in a green one, in the file's
/// language. The first lines show, and a row opens the rest. A choice of one column or two sits above them.
pub fn view(key: &str, language: &str, hunks: &[Vec<Line>], more: usize, look: Look) -> Node {
    view_in(key, language, hunks, more, look, false, false, None)
}

/// `view` with every line shown and no fold, for a pane that is the diff's stage. Unless `wrap`, a long line stays on one line
/// and the diff scrolls sideways as one, each side on its own side by side, so its rows stay lined up.
pub fn full(key: &str, language: &str, hunks: &[Vec<Line>], look: Look, wrap: bool) -> Node {
    view_in(key, language, hunks, 0, look, true, !wrap, None)
}

/// The diff, under `head` when it has one, which shares its line with the choice of columns.
#[allow(clippy::too_many_arguments)]
fn view_in(key: &str, language: &str, hunks: &[Vec<Line>], more: usize, look: Look, all: bool, scroll: bool, head: Option<Node>) -> Node {
    let total: usize = hunks.iter().map(Vec::len).sum();
    let asked = code_view::is_open(key);
    let size = || hunks.iter().flatten().map(|line| line.text.len()).sum();
    let open = all || (asked && code_view::take_room(size()));
    let shown = if open { total } else { total.min(code_view::FOLD_LINES) };
    let width = diff_preview::number_width(hunks);
    let mut left = shown;
    let mut parts: Vec<Node> = Vec::new();
    // Side by side with `scroll`: each side's column on its own, so it scrolls as one.
    let mut columns: (Vec<Node>, Vec<Node>) = (Vec::new(), Vec::new());
    let columned = scroll && look.split;
    for (h, hunk) in hunks.iter().enumerate() {
        if left == 0 {
            break;
        }
        let take = &hunk[..hunk.len().min(left)];
        left -= take.len();
        let gap = || muted("⋯").prop("size", "small").key(format!("gap-{h}"));
        if h > 0 && columned {
            columns.0.push(gap());
            columns.1.push(gap());
        } else if h > 0 {
            parts.push(gap());
        }
        for (g, group) in diff_preview::groups(take).iter().enumerate() {
            let pair = format!("{}-h{h}-g{g}", pair_name(key));
            if columned {
                let (old, new) = sides(group, language, width, true, &pair);
                columns.0.push(old.key(format!("h{h}-g{g}")));
                columns.1.push(new.key(format!("h{h}-g{g}")));
            } else {
                parts.push(group_node(group, language, width, look.split, all, &pair).key(format!("h{h}-g{g}")));
            }
        }
    }
    let sideways = |parts: Vec<Node>| stack().prop("gap", "none").prop("scroll", true).children(parts);
    let parts = match (scroll, columned) {
        (true, true) => vec![two(sideways(columns.0), sideways(columns.1))],
        (true, false) => vec![sideways(parts)],
        (false, _) => parts,
    };
    let fold = (!all && total > code_view::FOLD_LINES).then(|| code_view::toggle_row(key, code_view::label(total - shown, asked)));
    let no_room = (asked && !open).then(code_view::no_room);
    let more = (more > 0 && (open || total <= code_view::FOLD_LINES)).then(|| muted(format!("{} more", plural(more, "line"))));
    let switch = look.toggle.then(|| {
        let split = look.split;
        button(if split { "One column" } else { "Side by side" }, "ghost", false, move || drop(prefs::diff_split().set(!split))).prop("size", "sm")
    });
    let top = match (head, switch) {
        (None, None) => None,
        (None, Some(switch)) => Some(row().prop("justify", "end").child(switch)),
        (Some(head), switch) => Some(row().prop("gap", "s").prop("align", "center").child(head.prop("grow", true)).maybe(switch)),
    };
    // The pane's diff (`all`) sits sunk in a darker block, with one number a line; an ask's is a card with both.
    let block = card().child(stack().prop("gap", "none").maybe(top).children(parts).maybe(more).maybe(no_room).maybe(fold));
    if all { block.prop("variant", "well") } else { block }
}

/// A short name for the diff `key`, for its changes' `pair`s: Wings keeps a `pair` of 64 characters at most, and a key holds
/// the file's path.
fn pair_name(key: &str) -> String {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// One block of lines as a band in the tone of what it holds: red for removed, green for added, none for the rest. The
/// removed and added bands of one change share `pair`, for Wings to mark the words that changed between them.
fn band(lines: &[&Line], numbers: Numbers, width: usize, pad: usize, language: &str, tone: Option<(&str, &str)>) -> Node {
    let text = diff_preview::block_text(lines, numbers, width, pad);
    match tone {
        Some((tone, pair)) => diff_band(&text, language, tone, pair, diff_preview::gutter(numbers, width)),
        None => highlighted_code(&text, language).prop("variant", "band"),
    }
}

/// Two columns of the same width, side by side.
fn two(left: Node, right: Node) -> Node {
    row().prop("gap", "xs").prop("align", "start").child(stack().prop("grow", true).child(left)).child(stack().prop("grow", true).child(right))
}

/// A group's old side and new side, each with its own numbers. A side with nothing on it is left empty, so the other side's
/// band is the only tint; with `blank` it holds as many empty lines as the other, for a column of sides to stay lined up.
fn sides(group: &Group, language: &str, width: usize, blank: bool, pair: &str) -> (Node, Node) {
    match group {
        Group::Same(lines) => (band(lines, Numbers::Old, width, 0, language, None), band(lines, Numbers::New, width, 0, language, None)),
        Group::Change { old, new } => {
            let tall = old.len().max(new.len());
            let side = |lines: &[&Line], numbers, tone| match (lines.is_empty(), blank) {
                (false, _) => band(lines, numbers, width, tall, language, Some((tone, pair))),
                (true, true) => band(&[], numbers, width, tall, language, None),
                (true, false) => stack(),
            };
            (side(old, Numbers::Old, "danger"), side(new, Numbers::New, "success"))
        }
    }
}

fn group_node(group: &Group, language: &str, width: usize, split: bool, single: bool, pair: &str) -> Node {
    // One column: a run of unchanged lines, or the removed run and then the added one, each with both numbers.
    let one = |lines: &[&Line], tone: Option<&str>| band(lines, if single { Numbers::Single } else { Numbers::Both }, width, 0, language, tone.map(|tone| (tone, pair)));
    match (group, split) {
        (Group::Same(lines), false) => one(lines, None),
        (Group::Change { old, new }, false) => stack().prop("gap", "none").maybe((!old.is_empty()).then(|| one(old, Some("danger")))).maybe((!new.is_empty()).then(|| one(new, Some("success")))),
        (_, true) => {
            let (old, new) = sides(group, language, width, false, pair);
            two(old, new)
        }
    }
}

/// Reads the file of every ask that waits on an Edit, MultiEdit or Write, once each, and makes its diff. Called after each
/// line Claude Code prints, for the run `run`. A file that can't be read, or that the call doesn't fit, leaves the
/// change by the call's own words (`Peek::Sent`).
pub fn fetch(run: u32) {
    let wanted: Vec<(String, String, Value, String)> = chat::with(|c| {
        if c.run != run {
            return Vec::new();
        }
        let cwd = c.cwd.clone();
        c.session
            .items
            .iter_mut()
            .filter_map(|item| match item {
                Item::Ask(ask) if ask.answer.is_none() && ask.preview == Peek::Unasked && diff_preview::is_edit(&ask.tool) => {
                    ask.preview = Peek::Loading;
                    Some((ask.request.clone(), ask.tool.clone(), ask.input.clone(), cwd.clone()))
                }
                _ => None,
            })
            .collect()
    });
    for (request, tool, input, cwd) in wanted {
        task::spawn(async move {
            let preview = read(&cwd, &tool, &input).await;
            chat::with(|c| {
                let ask = c.session.items.iter_mut().find_map(|item| match item {
                    Item::Ask(ask) if ask.request == request => Some(ask),
                    _ => None,
                });
                if let Some(ask) = ask {
                    ask.preview = match preview {
                        Some(preview) => Peek::Ready(preview),
                        None => diff_preview::sent(&ask.tool, &ask.input).map_or(Peek::Unavailable, Peek::Sent),
                    };
                }
            });
        });
    }
}

/// The diff of a call, from its file as it is now. None where the file can't be read or the call doesn't fit it.
async fn read(cwd: &str, tool: &str, input: &Value) -> Option<Preview> {
    let path = diff_preview::path_of(input)?;
    let out = host::exec_in(cwd, "cat", &[path]).await.ok()?;
    let text = match out["code"].as_i64() {
        Some(0) => Some(out["stdout"].as_str()?.to_owned()).filter(|text| text.len() <= FILE_BYTES)?,
        // A path that isn't there is a file the call makes, what a Write to a new path does.
        _ if out["stderr"].as_str().is_some_and(|said| said.contains("No such file or directory")) => return diff_preview::build(tool, input, None),
        _ => return None,
    };
    diff_preview::build(tool, input, Some(&text))
}

/// Opens the change an ask waits on in the diff viewer, from the card's button.
fn open(request: &str) {
    let found = chat::with(|c| {
        let ask = c.session.items.iter().find_map(|item| match item {
            Item::Ask(ask) if ask.request == request => Some(ask),
            _ => None,
        })?;
        let Peek::Ready(preview) = &ask.preview else { return None };
        let path = diff_preview::path_of(&ask.input)?;
        let shown = wings_plugin::paths::slashed(relative(&c.cwd, path)).trim_start_matches('/').to_owned();
        Some((diff_preview::patch(&shown, preview), shown, c.cwd.clone(), c.folder.clone()))
    });
    if let Some((patch, title, cwd, folder)) = found {
        crate::edits_view::open(json!({ "title": title, "subtitle": folder, "cwd": cwd, "patch": patch, "focus": { "path": title, "side": "new" } }));
    }
}

#[cfg(test)]
mod tests {

    /// The subagent sidebar's diffs offered Side by side, which a sidebar is too narrow for: one column there, no switch.
    #[test]
    #[cfg(feature = "chat")]
    fn a_sidebar_draws_one_column_with_no_switch_and_a_tab_offers_both() {
        crate::chat::with(|c| {
            c.diff_split = true;
            let shown = look(c);
            if SIDEBAR {
                assert_eq!(shown, Look { split: false, toggle: false });
            } else {
                assert_eq!(shown, Look { split: true, toggle: true });
            }
            c.diff_split = false;
        });
    }
    use super::*;

    /// The removed and added bands of a change share a `pair`, in one column and side by side, with a `gutter` as long as
    /// what each line has before its text, so Wings marks the words that changed between them.
    #[test]
    fn the_two_bands_of_a_change_share_a_pair_past_their_gutters() {
        fn bands(node: &Value, out: &mut Vec<Value>) {
            if node["type"] == "Code" && node["props"]["tone"].is_string() {
                out.push(node["props"].clone());
            }
            node["children"].as_array().into_iter().flatten().for_each(|kid| bands(kid, out));
        }
        let line = |kind, old, new, text: &str| Line { kind, old, new, text: text.into() };
        let hunk = vec![line(Kind::Context, Some(9), Some(9), "same"), line(Kind::Removed, Some(10), None, "let a = first(x);"), line(Kind::Added, None, Some(10), "let a = second(x);")];
        for split in [false, true] {
            let mut found = Vec::new();
            bands(&wings_plugin::ui::tree_json(full(&format!("pane-diff-/{}/a.rs", "folder/".repeat(20)), "rs", std::slice::from_ref(&hunk), Look { split, toggle: false }, false)), &mut found);
            assert_eq!(found.iter().map(|props| props["tone"].as_str().unwrap()).collect::<Vec<_>>(), ["danger", "success"], "split {split}");
            let pair = found[0]["pair"].as_str().expect("a pair");
            assert!(pair.chars().count() <= 64, "Wings drops a longer pair: {pair}");
            assert_eq!(found[1]["pair"], pair, "split {split}");
            for props in &found {
                let first = props["code"].as_str().unwrap().lines().next().unwrap();
                let gutter = props["gutter"].as_u64().unwrap() as usize;
                assert!(first.chars().skip(gutter).collect::<String>().starts_with("let a = "), "{first:?} past {gutter}");
            }
        }
    }

    /// With Wrap off each band scrolled sideways on its own, so a thumb lay over the line under a one-line band and the
    /// sides' rows went out of line as they scrolled. The diff scrolls as one, each side as one column side by side, and the
    /// two columns hold as many lines child for child, a side with nothing on it as blank lines.
    #[test]
    fn without_wrap_the_diff_scrolls_as_one_and_its_sides_stay_lined_up() {
        fn find<'a>(node: &'a Value, keep: &dyn Fn(&Value) -> bool, out: &mut Vec<&'a Value>) {
            if keep(node) {
                out.push(node);
            }
            node["children"].as_array().into_iter().flatten().for_each(|kid| find(kid, keep, out));
        }
        fn lines(node: &Value) -> usize {
            let mut codes = Vec::new();
            find(node, &|node| node["type"] == "Code", &mut codes);
            codes.iter().map(|code| code["props"]["code"].as_str().unwrap().split('\n').count()).sum::<usize>().max(1)
        }
        let line = |kind, old, new, text: &str| Line { kind, old, new, text: text.into() };
        let first = vec![line(Kind::Context, Some(1), Some(1), "fn a() {"), line(Kind::Removed, Some(2), None, "    old();"), line(Kind::Added, None, Some(2), "    new();"), line(Kind::Added, None, Some(3), "    more();")];
        let second = vec![line(Kind::Context, Some(9), Some(10), "}"), line(Kind::Added, None, Some(11), "fn b() {}")];
        let hunks = [first, second];
        for (split, wrap) in [(false, false), (true, false), (false, true), (true, true)] {
            let tree = wings_plugin::ui::tree_json(full("pane-diff-/a.rs", "rs", &hunks, Look { split, toggle: false }, wrap));
            let mut scrolls = Vec::new();
            find(&tree, &|node| node["props"]["scroll"] == true, &mut scrolls);
            assert!(scrolls.iter().all(|node| node["type"] == "Stack"), "no band scrolls on its own, split {split} wrap {wrap}");
            assert_eq!(scrolls.len(), if wrap { 0 } else if split { 2 } else { 1 }, "split {split} wrap {wrap}");
            if let [old, new] = scrolls[..] {
                let (old, new) = (old["children"].as_array().unwrap(), new["children"].as_array().unwrap());
                assert_eq!(old.len(), new.len());
                assert_eq!(old.iter().map(lines).collect::<Vec<_>>(), new.iter().map(lines).collect::<Vec<_>>(), "rows line up");
            }
        }
    }

    #[test]
    fn the_choice_is_offered_and_kept_at_any_width() {
        // A sidebar shows one column with no choice: the test above covers it.
        if SIDEBAR {
            return;
        }
        chat::with(|c| {
            for narrow in [None, Some(false), Some(true)] {
                c.narrow = narrow;
                c.diff_split = true;
                assert_eq!(look(c), Look { split: true, toggle: true });
                c.diff_split = false;
                assert_eq!(look(c), Look { split: false, toggle: true });
            }
            c.narrow = None;
        });
    }

    #[test]
    fn an_ask_shows_its_diff_only_when_the_whole_change_is_in_it() {
        let input = serde_json::json!({ "file_path": "/a/b.rs", "old_string": "a", "new_string": "b" });
        let preview = diff_preview::build("Edit", &input, Some("a\n")).unwrap();
        let mut ask = crate::session::Ask {
            request: "r".into(),
            tool: "Edit".into(),
            summary: String::new(),
            detail: String::new(),
            cut_short: false,
            reason: None,
            caution: false,
            suggestions: Vec::new(),
            input,
            preview: Peek::Loading,
            asked: 0,
            answer: None,
            helper: None,
            waits: true,
        };
        assert!(ask_diff(&ask).is_none());
        ask.preview = Peek::Ready(preview.clone());
        assert!(ask_diff(&ask).is_some());
        // The text of the ask was too long for the card, but the diff holds the whole change: it shows.
        ask.cut_short = true;
        assert!(ask_diff(&ask).is_some());
        ask.cut_short = false;
        ask.preview = Peek::Ready(Preview { more: 3, ..preview });
        assert!(ask_diff(&ask).is_none());
        ask.preview = Peek::Unavailable;
        assert!(ask_diff(&ask).is_none());
    }
}

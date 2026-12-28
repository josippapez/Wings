//! A code block of the conversation, in a reply or in a tool's output: one `Code` node that Wings colours by its language,
//! cut to its first `FOLD_LINES` lines with a row under it that opens the rest in place and shuts it again. Folded, only
//! the shown lines are sent, so a block of thousands of lines costs what a short one does; its Copy button, where it has
//! one, copies from the item's own text and so copies all of it. Which blocks are open is kept here, by a key the caller
//! makes of the item and the block's place in it, so it survives the page being built again.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
};

use wings_plugin::{
    markdown::highlighted_code,
    ui::{Node, button, muted, row, stack},
};

use crate::session::first_lines;

/// A block with more lines than this shows this many, and a row to open the rest.
pub const FOLD_LINES: usize = 20;
/// A folded block shows no more characters than this: a minified file or a JSON answer is one line of any length.
pub const FOLD_CHARS: usize = 4_000;
/// How many characters the opened blocks of one page show together. Wings refuses a page over 2 MB, and with it the button
/// that shuts a block, so past this an opened block stays folded and says why.
const OPEN_CHARS: usize = 1_000_000;
/// What a block says that is open but has no room left.
const NO_ROOM: &str = "Too much is open to show the rest here. Close another long block first.";

thread_local! {
    /// What is left of `OPEN_CHARS` in the page being built.
    static ROOM: Cell<usize> = const { Cell::new(OPEN_CHARS) };
    /// The blocks opened past their first lines, by key.
    static OPEN: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// The key of the block with what the call `id` printed, while it runs and once it ended.
pub fn output_key(id: &str) -> String {
    format!("out-{id}")
}

pub fn is_open(key: &str) -> bool {
    OPEN.with(|open| open.borrow().contains(key))
}

/// A page starts to be built: its opened blocks have all their room again.
pub fn start_page() {
    ROOM.set(OPEN_CHARS);
}

/// Whether the page has room for a block of `size` characters whole, which takes it.
pub fn take_room(size: usize) -> bool {
    let left = ROOM.get().checked_sub(size);
    ROOM.set(left.unwrap_or(ROOM.get()));
    left.is_some()
}

/// The line under an opened block the page has no room for.
pub fn no_room() -> Node {
    muted(NO_ROOM).prop("size", "small")
}

pub fn toggle(key: &str) {
    OPEN.with(|open| {
        let mut open = open.borrow_mut();
        if !open.remove(key) {
            open.insert(key.to_owned());
        }
    });
}

/// What a block shows: the text, and the row that folds it. `row` is None for a block short enough to show whole.
#[derive(Debug, PartialEq)]
pub struct Plan<'a> {
    pub shown: &'a str,
    pub row: Option<String>,
}

/// What the row under a folded block says: how many lines it opens, or Show less once it is open.
pub fn label(hidden: usize, open: bool) -> String {
    match (open, hidden) {
        (true, _) => "Show less".to_owned(),
        (false, 1) => "Show 1 more line".to_owned(),
        (false, hidden) => format!("Show {hidden} more lines"),
    }
}

/// `label` for a block cut inside a line, where a count of lines says nothing.
fn all_label(code: &str, open: bool) -> String {
    if open { "Show less".to_owned() } else { format!("Show all ({} characters)", wings_plugin::format::grouped(code.chars().count() as u64)) }
}

/// The row that opens and shuts the block `key`.
pub fn toggle_row(key: &str, label: String) -> Node {
    let key = key.to_owned();
    row().child(button(label, "ghost", false, move || toggle(&key)).prop("size", "sm"))
}

pub fn plan(code: &str, open: bool) -> Plan<'_> {
    let (head, hidden) = first_lines(code, FOLD_LINES);
    if let Some((end, _)) = head.char_indices().nth(FOLD_CHARS) {
        return Plan { shown: if open { code } else { &code[..end] }, row: Some(all_label(code, open)) };
    }
    match (hidden, open) {
        (0, _) => Plan { shown: code, row: None },
        (hidden, true) => Plan { shown: code, row: Some(label(hidden, true)) },
        (hidden, false) => Plan { shown: head, row: Some(label(hidden, false)) },
    }
}

/// A file read as Claude Code prints it has a line number and an arrow or a tab before each line. They are taken off, so
/// the colours read the code. Output where fewer than half the lines have one is left as it is.
pub fn unnumbered(output: &str) -> String {
    fn code(line: &str) -> Option<&str> {
        let line = line.trim_start();
        let digits = line.bytes().take_while(u8::is_ascii_digit).count();
        let rest = &line[digits..];
        if digits == 0 { None } else { rest.strip_prefix('→').or_else(|| rest.strip_prefix('\t')) }
    }
    let lines: Vec<&str> = output.lines().collect();
    let numbered = lines.iter().filter(|line| code(line).is_some()).count();
    if numbered == 0 || numbered * 2 < lines.len() {
        return output.to_owned();
    }
    lines.iter().map(|line| code(line).unwrap_or(*line)).collect::<Vec<_>>().join("\n")
}

/// The language a file's name says, for the colours: its extension, or the whole name where it has none (`Dockerfile`).
/// Wings colours only what it has a grammar for.
pub fn language_of_path(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension,
        _ => name,
    }
}

/// The language a fence's info string names: its first word, as in "ts title=a.ts" or "rust,ignore".
pub fn fence_language(info: &str) -> &str {
    let info = info.trim();
    let end = info.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '+' | '-' | '#' | '.'))).unwrap_or(info.len());
    &info[..end]
}

/// `code` as a block in `language` (a fence's name or an extension; empty for none), folded unless it is short or you
/// opened it. `key` names it among the page's blocks.
pub fn block(key: &str, code: &str, language: &str) -> Node {
    block_in(key, code, language, false)
}

/// `block` for what a command printed, whose end says how it went (a test run's count, the error it stopped on): folded, it
/// shows its last `FOLD_LINES` lines, with a row over them that opens the lines before.
pub fn tail_block(key: &str, code: &str, language: &str) -> Node {
    let (mut tail, hidden) = last_lines(code, FOLD_LINES);
    let long = tail.char_indices().rev().nth(FOLD_CHARS - 1).filter(|(start, _)| *start > 0);
    if hidden == 0 && long.is_none() {
        return highlighted_code(code, language).prop("scroll", false);
    }
    let asked = is_open(key);
    let open = asked && take_room(code.len());
    let label = match (asked, hidden) {
        _ if long.is_some() => all_label(code, asked),
        (true, _) => "Show less".to_owned(),
        (false, 1) => "Show 1 earlier line".to_owned(),
        (false, hidden) => format!("Show {hidden} earlier lines"),
    };
    if let Some((start, _)) = long {
        tail = &tail[start..];
    }
    stack().prop("gap", "xs").child(toggle_row(key, label)).maybe((asked && !open).then(no_room)).child(highlighted_code(if open { code } else { tail }, language).prop("scroll", false)).key(key)
}

/// The last `n` lines of `code`, and how many lines come before them.
fn last_lines(code: &str, n: usize) -> (&str, usize) {
    let total = code.lines().count();
    if total <= n {
        return (code, 0);
    }
    let before = total - n;
    let start = code.split_inclusive('\n').take(before).map(str::len).sum();
    (&code[start..], before)
}

/// `block` for a reply's code, whose long lines stay whole and scroll sideways, or with `wrap` go on under their start.
pub fn reply_block(key: &str, code: &str, language: &str, wrap: bool) -> Node {
    block_in(key, code, language, !wrap)
}

/// A line of more characters than this may not fit a block: a narrow tab, or one beside the panel, shows about this many.
const LONG: usize = 48;

/// Whether `code` as a block shows it may have a line that doesn't fit, which its Wrap button is for.
pub fn has_long_line(key: &str, code: &str) -> bool {
    plan(code, is_open(key)).shown.lines().any(|line| line.chars().nth(LONG).is_some())
}

fn block_in(key: &str, code: &str, language: &str, scroll: bool) -> Node {
    let Plan { shown, row } = plan(code, is_open(key));
    let Some(label) = row else {
        return highlighted_code(shown, language).prop("scroll", scroll);
    };
    let full = is_open(key) && !take_room(code.len());
    let shown = if full { plan(code, false).shown } else { shown };
    stack().prop("gap", "xs").child(highlighted_code(shown, language).prop("scroll", scroll)).maybe(full.then(no_room)).child(toggle_row(key, label)).key(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> String {
        (1..=n).map(|at| format!("line {at}")).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_long_block_shows_twenty_lines_and_says_how_many_it_keeps_back() {
        let code = lines(50);
        let folded = plan(&code, false);
        assert_eq!(folded.shown.lines().count(), 20);
        assert_eq!(folded.shown.lines().last(), Some("line 20"));
        assert_eq!(folded.row.as_deref(), Some("Show 30 more lines"));
        assert_eq!(plan(&lines(21), false).row.as_deref(), Some("Show 1 more line"));
    }

    #[test]
    fn opening_it_shows_every_line_and_the_row_reads_show_less() {
        let code = lines(50);
        let open = plan(&code, true);
        assert_eq!(open.shown, code);
        assert_eq!(open.row.as_deref(), Some("Show less"));
    }

    #[test]
    fn a_block_of_twenty_lines_or_fewer_shows_whole_with_no_row() {
        for n in [1, 19, 20] {
            let code = lines(n);
            assert_eq!(plan(&code, false), Plan { shown: &code, row: None }, "{n}");
        }
        assert_eq!(plan("", false), Plan { shown: "", row: None });
        // A trailing newline is no extra line.
        assert_eq!(plan(&format!("{}\n", lines(20)), false).row, None);
    }

    #[test]
    fn a_click_opens_one_block_and_a_second_shuts_it_and_blocks_are_told_apart_by_key() {
        assert!(!is_open("code-3-0"));
        toggle("code-3-0");
        assert!(is_open("code-3-0") && !is_open("code-3-1") && !is_open("code-4-0"));
        toggle("code-3-0");
        assert!(!is_open("code-3-0"));
    }

    #[test]
    fn a_folded_block_of_thousands_of_lines_is_as_few_nodes_as_one_of_fifty() {
        let (few, many) = (lines(50), lines(5_000));
        assert_eq!(block("few", &few, "rust").count(), block("many", &many, "rust").count());
        assert_eq!(plan(&many, false).shown.lines().count(), FOLD_LINES);
        // A block that fits has no row, so it is the one node.
        assert_eq!(block("short", &lines(5), "rust").count(), 1);
    }

    /// A minified file or a JSON answer is one line of any length: folded it shows a block's worth, and opened all of it.
    #[test]
    fn one_very_long_line_folds_by_its_characters_and_opens_whole() {
        let code = "é".repeat(83_000);
        let folded = plan(&code, false);
        assert_eq!((folded.shown.chars().count(), folded.row.as_deref()), (FOLD_CHARS, Some("Show all (83,000 characters)")));
        assert_eq!(plan(&code, true), Plan { shown: &code, row: Some("Show less".into()) });
        let json = |key: &str| wings_plugin::ui::tree_json(tail_block(key, &code, "")).to_string();
        assert_eq!(json("long-tail").matches('é').count(), FOLD_CHARS);
        toggle("long-tail");
        assert_eq!(json("long-tail").matches('é').count(), 83_000);
        toggle("long-tail");
    }

    /// Wings refuses a page over 2 MB, and the button that would shut a block with it.
    #[test]
    fn opened_blocks_past_the_pages_room_stay_folded_and_say_why() {
        let code = lines(20_000);
        let keys: Vec<String> = (0..20).map(|n| format!("room-{n}")).collect();
        keys.iter().for_each(|key| toggle(key));
        for _ in 0..2 {
            start_page();
            let page: Vec<String> = keys.iter().map(|key| wings_plugin::ui::tree_json(block(key, &code, "")).to_string()).collect();
            assert!(page.iter().map(String::len).sum::<usize>() < 2 * 1024 * 1024);
            assert!(page[0].contains("line 20000") && !page[0].contains(NO_ROOM));
            assert!(page[19].contains(NO_ROOM) && page[19].contains("Show less") && !page[19].contains("line 20000"));
        }
        start_page();
        keys.iter().for_each(|key| toggle(key));
    }

    /// A command's output folds to its end, where a test run's count or the error it stopped on is, and opens its start.
    #[test]
    fn a_long_output_shows_its_last_lines_under_a_row_that_opens_the_earlier_ones() {
        let shown = |node: Node| wings_plugin::ui::tree_json(node).to_string();
        let folded = shown(tail_block("out-t1", &format!("{}\n", lines(50)), ""));
        assert!(folded.contains("Show 30 earlier lines") && folded.contains("line 50") && folded.contains("line 31\\n"), "{folded}");
        assert!(!folded.contains("line 30\\n"), "{folded}");
        assert!(folded.find("Show 30 earlier lines") < folded.find("line 31"), "the row is over the lines: {folded}");
        toggle("out-t1");
        let open = shown(tail_block("out-t1", &lines(50), ""));
        assert!(open.contains("Show less") && open.contains("line 1\\n"), "{open}");
        toggle("out-t1");
        assert!(shown(tail_block("out-t2", &lines(21), "")).contains("Show 1 earlier line"));
        // One that fits is the one node.
        assert_eq!(tail_block("out-t3", &lines(20), "").count(), 1);
    }

    #[test]
    fn a_block_has_a_long_line_only_where_it_shows_one() {
        let long = "x".repeat(LONG + 1);
        assert!(has_long_line("long", &format!("short\n{long}")));
        assert!(!has_long_line("fits", &"é".repeat(LONG)), "counted in characters");
        // Behind the fold, it counts once the block is open.
        let folded = format!("{}\n{long}", lines(FOLD_LINES + 5));
        assert!(!has_long_line("folded-long", &folded));
        toggle("folded-long");
        assert!(has_long_line("folded-long", &folded));
        toggle("folded-long");
    }

    #[test]
    fn a_read_loses_its_line_numbers_and_other_output_is_left_alone() {
        assert_eq!(unnumbered("     1→const a = 1;\n     2→\n    10→export {};"), "const a = 1;\n\nexport {};");
        assert_eq!(unnumbered("     1\tfn main() {}"), "fn main() {}");
        // A line that is no number's, among many that are, stays as it is.
        assert_eq!(unnumbered("   1→a\n   2→b\n<note>"), "a\nb\n<note>");
        let printed = "Found 3 files\nsrc/a.ts\n2 tests failed";
        assert_eq!(unnumbered(printed), printed);
        assert_eq!(unnumbered(""), "");
    }

    #[test]
    fn a_fence_names_its_language_by_its_first_word() {
        assert_eq!(fence_language("rust"), "rust");
        assert_eq!(fence_language(" ts title=a.ts"), "ts");
        assert_eq!(fence_language("rust,ignore"), "rust");
        assert_eq!(fence_language("c++"), "c++");
        assert_eq!(fence_language(""), "");
        assert_eq!(fence_language("{.python}"), "");
    }

    #[test]
    fn the_language_comes_from_the_extension_or_the_whole_name() {
        assert_eq!(language_of_path("/work/shop/src/checkout.ts"), "ts");
        assert_eq!(language_of_path("src\\lib.rs"), "rs");
        assert_eq!(language_of_path("archive.tar.gz"), "gz");
        assert_eq!(language_of_path("/work/Dockerfile"), "Dockerfile");
        assert_eq!(language_of_path("/work/.gitignore"), ".gitignore");
        assert_eq!(language_of_path(""), "");
    }
}

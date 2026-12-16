//! The conversation's rows for tool calls: pictures drawn from the call's stored input and result.

use wings_plugin::ui::tree_json;

use super::*;

fn tool(id: &str, name: &str, summary: &str, detail: Detail, output: Option<(&str, bool)>) -> Tool {
    Tool { id: id.into(), name: name.into(), summary: summary.into(), output: output.map(|(text, failed)| (text.to_owned(), failed)), detail, input: Default::default(), images: Vec::new() }
}

fn bash(id: &str, command: &str, output: Option<(&str, bool)>) -> Tool {
    tool(id, "Bash", command, Detail::Command(command.to_owned()), output)
}

fn row_of(tool: &Tool) -> String {
    chat::with(|c| {
        c.cwd = "/shop".into();
        tree_json(step(tool, false, c)).to_string()
    })
}

#[test]
fn a_finished_search_row_has_its_match_bars_and_says_how_many_matches_in_how_many_files() {
    let output = "src/cart/discount.ts:59:a\nsrc/cart/discount.ts:61:b\nsrc/cart/totals.ts:3:c";
    let shown = row_of(&bash("s1", "rg -n 'round' src", Some((output, false))));
    assert!(shown.contains("Searched") && shown.contains("3 matches in 2 files"), "{shown}");
    assert!(shown.contains("\"type\":\"Svg\"") && shown.contains("\"rect\""), "the columns: {shown}");
    assert!(!shown.contains("\"Spinner\"") && !shown.contains("\"since\""), "a record does not move: {shown}");
}

#[test]
fn an_edit_row_has_a_five_square_diffstat_and_its_counts() {
    let diff = crate::session::Diff { added: 14, removed: 5, lines: Vec::new(), more: 0 };
    let shown = row_of(&tool("e1", "Edit", "/shop/src/cart/discount.ts", Detail::Diff(diff), Some(("updated", false))));
    assert!(shown.contains("Edited") && shown.contains("src/cart/discount.ts") && shown.contains("+14 −5"), "{shown}");
    assert_eq!(shown.matches("\"rect\"").count(), 5, "five squares: {shown}");
}

#[test]
fn a_failed_test_row_says_its_counts_in_danger_with_a_pass_and_fail_bar() {
    let output = "Exit code 101\ntest cart::a ... FAILED\ntest result: FAILED. 38 passed; 2 failed; 1 ignored; 0 measured";
    let shown = row_of(&bash("t1", "cargo test cart", Some((output, true))));
    assert!(shown.contains("Ran tests") && shown.contains("38 passed, 2 failed"), "{shown}");
    let at = shown.find("38 passed, 2 failed").unwrap();
    let after = &shown[at..];
    assert!(after.find("\"tone\":\"danger\"").is_some_and(|tone| tone < after.find("\"type\":\"Text\"").unwrap_or(usize::MAX) || tone < 200), "danger tone on the summary: {shown}");
    assert!(shown.contains("\"Meter\""), "the bar: {shown}");
    // The reason is the row's summary: no second tail under it.
    assert!(!shown.contains("cart::a"), "{shown}");
}

#[test]
fn an_opened_test_row_adds_the_parsed_picture_over_the_output() {
    let output = "Exit code 101\ntest cart::a ... FAILED\ntest result: FAILED. 38 passed; 2 failed; 1 ignored; 0 measured";
    let call = bash("t2", "cargo test cart", Some((output, true)));
    let opened = chat::with(|c| tree_json(step(&call, true, c)).to_string());
    assert!(opened.contains("2 failed") && opened.contains("exit 101") && opened.contains("cart::a"), "{opened}");
}

#[test]
fn a_call_drawn_elsewhere_keeps_its_old_row() {
    let shown = row_of(&tool("k1", "Skill", "release-notes", Detail::Plain, Some(("done", false))));
    assert!(shown.contains("Skill") && shown.contains("\"✓\""), "{shown}");
}

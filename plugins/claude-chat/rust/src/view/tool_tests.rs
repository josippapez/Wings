//! The board's rows and Live cards for tool calls: pictures drawn from the call's stored input and result.

use serde_json::{Value, json};
use wings_plugin::ui::{stack, tree_json};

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

fn heard(line: Value) {
    let run = chat::with(|c| c.run);
    chat::hear(run, &line);
}

fn call(id: &str, name: &str, input: Value, at: &str) {
    heard(json!({ "type": "assistant", "timestamp": at, "message": { "content": [{ "type": "tool_use", "id": id, "name": name, "input": input }] } }));
}

fn result(id: &str, content: &str, error: bool) {
    heard(json!({ "type": "user", "timestamp": "2026-12-06T10:00:30.000Z", "message": { "content": [{ "type": "tool_result", "tool_use_id": id, "content": content, "is_error": error }] } }));
}

fn working_turn() {
    chat::with(|c| {
        c.cwd = "/shop".into();
        c.session = Session::default();
        c.session.working = true;
    });
    heard(json!({ "type": "user", "message": { "content": "Fix the rounding" } }));
}

fn live_json() -> String {
    chat::with(|c| tree_json(stack().children(crate::live_stack::body(c))).to_string())
}

#[test]
fn a_running_test_card_has_a_spinner_and_a_counting_time_and_no_result_yet() {
    working_turn();
    call("t1", "Bash", json!({ "command": "sh scripts/build.sh cargo test --lib cart" }), "2026-12-06T10:00:00.000Z");
    let shown = live_json();
    assert!(shown.contains("Tests") && shown.contains("cargo test --lib cart"), "{shown}");
    assert!(shown.contains("\"Spinner\"") && shown.contains("\"since\""), "{shown}");
    assert!(shown.contains("Claude Code prints no output while a command runs"), "{shown}");
}

#[test]
fn a_running_search_shows_its_pattern_and_scope_as_chips() {
    working_turn();
    call("s1", "Bash", json!({ "command": "rg -n 'TODO|FIXME' src -g '*.ts'" }), "2026-12-06T10:00:00.000Z");
    let shown = live_json();
    assert!(shown.contains("TODO|FIXME") && shown.contains("\"src\"") && shown.contains("*.ts"), "{shown}");
}

#[test]
fn a_finished_read_card_has_its_range_and_check_and_a_failed_one_its_error_in_danger() {
    working_turn();
    call("r1", "Read", json!({ "file_path": "/shop/src/cart/discount.ts", "offset": 40, "limit": 79 }), "2026-12-06T10:00:00.000Z");
    result("r1", "    40→export function a() {\n    41→  return 1\n   118→}", false);
    let shown = live_json();
    assert!(shown.contains("Read") && shown.contains("lines 40 to 118") && shown.contains("export function a()"), "{shown}");
    assert!(shown.contains("M20 6 9 17l-5-5") && !shown.contains("\"Spinner\""), "a check, nothing moves: {shown}");
    call("e1", "Edit", json!({ "file_path": "/shop/a.ts", "old_string": "x", "new_string": "y" }), "2026-12-06T10:00:31.000Z");
    result("e1", "String to replace not found in file.", true);
    let shown = live_json();
    assert!(shown.contains("String to replace not found in file.") && shown.contains("\"tone\":\"danger\""), "{shown}");
}

#[test]
fn running_cards_come_before_the_ones_that_ended_and_they_go_when_the_turn_ends() {
    working_turn();
    call("r1", "Read", json!({ "file_path": "/shop/a.ts" }), "2026-12-06T10:00:00.000Z");
    result("r1", "     1→a", false);
    call("t1", "Bash", json!({ "command": "cargo test" }), "2026-12-06T10:00:31.000Z");
    let shown = live_json();
    assert!(shown.find("\"Tests\"") < shown.find("\"Read\""), "{shown}");
    chat::with(|c| c.session.working = false);
    let ended = live_json();
    assert!(!ended.contains("\"Tests\"") && !ended.contains("\"Read\""), "cleared when the turn ends: {ended}");
}

#[test]
fn a_card_keeps_its_place_when_its_call_ends() {
    working_turn();
    call("t1", "Bash", json!({ "command": "cargo test" }), "2026-12-06T10:00:00.000Z");
    call("r1", "Read", json!({ "file_path": "/shop/a.ts" }), "2026-12-06T10:00:01.000Z");
    result("r1", "     1→a", false);
    // Newest first: the read that ended is still above the test run that began before it.
    let before = live_json();
    assert!(before.find("\"Read\"") < before.find("\"Tests\""), "{before}");
    result("t1", "test result: ok", false);
    let after = live_json();
    assert!(after.find("\"Read\"") < after.find("\"Tests\""), "no card jumped when the run ended: {after}");
}

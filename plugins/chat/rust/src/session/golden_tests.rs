//! Goldens: what each recorded Claude Code stream in `tests/` turns into, as the events its lines make, the
//! `wings.session.v1` frames the session tells its conversation (`frames.rs`, `rows.rs`), what the session
//! that heard them keeps, and the page the chat draws for it. They hold the chat's look and reading still while its screens move onto the
//! shared session format. `UPDATE_GOLDENS=1` writes them again; look at the diff before keeping it.

use super::*;

const GOLDENS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/goldens");

/// Compares `got` with the golden `name`, or writes it when `UPDATE_GOLDENS` is set.
fn check(name: &str, got: &str) {
    let path = format!("{GOLDENS}/{name}");
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::create_dir_all(GOLDENS).unwrap();
        std::fs::write(&path, got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("{path} is missing: run with UPDATE_GOLDENS=1"));
    assert!(want == got, "{name} changed: run with UPDATE_GOLDENS=1 and read the diff");
}

/// The events each line makes, one per row under the line's number, and the page of a chat that heard all of them.
fn golden(fixture: &str, stream: &str) {
    let mut session = Session::default();
    session.frames = frames::Frames::new("/work");
    let mut events = String::new();
    let mut blocks = claude_in::Blocks::default();
    let mut sent = String::new();
    for (line_at, line) in stream.lines().filter(|line| !line.trim().is_empty()).enumerate() {
        let line: Value = serde_json::from_str(line).unwrap();
        events.push_str(&format!("line {}\n", line_at + 1));
        sent.push_str(&format!("line {}\n", line_at + 1));
        for event in claude_in::events(&line, &mut blocks) {
            events.push_str(&format!("  {event:?}\n"));
        }
        let told = session.told.len();
        let before: Vec<(String, Option<String>)> = (0..session.items.len()).map(|at| (format!("{:?}", session.items[at]), session.entry_id(at).map(str::to_owned))).collect();
        session.hear(&line);
        // A row keeps its node's key (its entry) as long as it is there, also when the line changes it (a call's output),
        // so the page keeps what Wings holds of it: an open fold, a scroll place. An entry may only go with its row.
        for (at, (was, id)) in before.iter().enumerate() {
            let Some(id) = id else { continue };
            if session.place_of_entry(id).is_none() {
                let same = session.items.get(at).is_some_and(|item| *was == format!("{item:?}"));
                assert!(!same, "{fixture}: row {at} lost its entry {id} on line {}", line_at + 1);
            }
        }
        for frame in &session.told[told..] {
            sent.push_str(&format!("  {}\n", frame.to_json()));
        }
    }
    check(&format!("{fixture}.events.txt"), &events);
    check(&format!("{fixture}.frames.txt"), &sent);
    // What the session took from the lines that the page may not show yet (a dialog that isn't open, a menu's models).
    let s = &session;
    let state = format!(
        "{:#?}\n",
        (
            (&s.items, &s.title, s.titled, &s.mode, &s.models, &s.commands),
            (&s.limits, s.limits_answered, &s.context, &s.usage_view, &s.context_view, &s.view_error),
            (&s.prompts, &s.rewind, &s.restored),
        )
    );
    check(&format!("{fixture}.session.txt"), &state);
    let page = crate::chat::with(|c| {
        c.session = session;
        wings_plugin::ui::tree_json(crate::view::chat_page(c))
    });
    check(&format!("{fixture}.page.json"), &(serde_json::to_string_pretty(&page).unwrap() + "\n"));
}

macro_rules! goldens {
    ($($name:ident),*) => {$(
        #[test]
        fn $name() {
            golden(stringify!($name), include_str!(concat!("../../tests/", stringify!($name), ".jsonl")));
        }
    )*};
}

goldens!(turn, image_turn, handback, failed_command, plugins, setup, notices, mods_probe, replies);

/// The `/usage` answer, one line in a `.json` file.
#[test]
fn usage() {
    golden("usage", include_str!("../../tests/usage.json"));
}

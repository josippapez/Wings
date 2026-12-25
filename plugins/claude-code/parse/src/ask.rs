//! The words of a permission card: what the tool is asked to do, why, and the field you can edit before allowing.

use serde_json::Value;

use crate::{REASON_KEPT, cut, is_shell};

/// The input field of a tool's ask that a card lets you edit before allowing: a command, a file's new content, the text
/// an edit puts in.
pub fn edit_key(tool: &str) -> Option<&'static str> {
    match tool {
        tool if is_shell(tool) => Some("command"),
        "Write" => Some("content"),
        "Edit" => Some("new_string"),
        _ => None,
    }
}

/// An option's preview, when it has one with something in it.
pub fn option_preview(option: &Value) -> Option<&str> {
    option["preview"].as_str().filter(|preview| !preview.trim().is_empty())
}

/// What a tool is asked to do, as a permission card shows it: the whole command, the change an edit makes, the file a
/// write leaves, else the input as Claude sent it. Whatever else the input holds follows as JSON, so nothing that runs is
/// left off the card.
pub fn ask_detail(tool: &str, input: &Value) -> String {
    ask_text(tool, input, true)
}

/// `ask_detail` without the lines of an edit or a write: its path, and what else the input holds. A card that draws the change
/// as a diff shows this above it.
pub fn ask_head(tool: &str, input: &Value) -> String {
    ask_text(tool, input, false)
}

pub fn ask_text(tool: &str, input: &Value, whole: bool) -> String {
    let field = |key: &str| shown(input[key].as_str().unwrap_or_default(), true);
    let change = |edit: &Value| {
        let lines = |key: &str, mark: &str| edit[key].as_str().unwrap_or_default().lines().map(|line| format!("{mark} {}", shown(line, true))).collect::<Vec<_>>();
        let every = if edit["replace_all"] == true { "Every match of:\n" } else { "" };
        format!("{every}{}\n{}", lines("old_string", "−").join("\n"), lines("new_string", "+").join("\n"))
    };
    let (said, keys): (String, &[&str]) = match tool {
        // A command's description is Claude's words about it, which don't run.
        tool if is_shell(tool) => (shown(input["command"].as_str().unwrap_or_default().trim(), false), &["command", "description"]),
        "Edit" if !whole => (field("file_path"), &["file_path", "old_string", "new_string", "replace_all"]),
        "MultiEdit" if !whole => (field("file_path"), &["file_path", "edits"]),
        "Write" if !whole => (field("file_path"), &["file_path", "content"]),
        "Edit" => (format!("{}\n\n{}", field("file_path"), change(input)), &["file_path", "old_string", "new_string", "replace_all"]),
        "MultiEdit" => {
            let edits = input["edits"].as_array().map(Vec::as_slice).unwrap_or_default();
            (format!("{}\n\n{}", field("file_path"), edits.iter().map(change).collect::<Vec<_>>().join("\n\n")), &["file_path", "edits"])
        }
        "Write" => (format!("{}\n\n{}", field("file_path"), shown(input["content"].as_str().unwrap_or_default(), false)), &["file_path", "content"]),
        _ => (String::new(), &[]),
    };
    let rest: serde_json::Map<String, Value> = input.as_object().into_iter().flatten().filter(|(key, _)| !keys.contains(&key.as_str())).map(|(key, value)| (key.clone(), value.clone())).collect();
    let rest = (!rest.is_empty()).then(|| shown(&serde_json::to_string_pretty(&rest).unwrap_or_default(), false));
    let outside = (input["dangerouslyDisableSandbox"] == true).then(|| "Runs outside the sandbox.".to_owned());
    [outside, Some(said).filter(|said| !said.is_empty()), rest].into_iter().flatten().collect::<Vec<_>>().join("\n\n")
}

/// `text` as a card can show it truthfully: printable ASCII, letters and digits stay, and every other character is
/// written out as `\u{…}`, so nothing invisible, nothing that turns text around and nothing that looks like something
/// else hides in what you allow. A field that is one line, like a path, writes out its line breaks and tabs too.
pub fn shown(text: &str, one_line: bool) -> String {
    let plain = |c: char| {
        matches!(c, ' '..='~')
            || (!one_line && matches!(c, '\n' | '\t'))
            // Hangul fillers are letters that draw nothing.
            || (!c.is_ascii() && c.is_alphanumeric() && !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}'))
    };
    text.chars().map(|c| if plain(c) { c.to_string() } else { format!("\\u{{{:x}}}", c as u32) }).collect()
}

/// Why Claude Code asks, in one line: its title, description and reason, without what two of them say alike.
pub fn reason(request: &Value) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    for key in ["title", "description", "decision_reason"] {
        if let Some(said) = request[key].as_str().map(unescaped).filter(|said| !said.is_empty() && !parts.contains(said)) {
            parts.push(said);
        }
    }
    (!parts.is_empty()).then(|| cut(&parts.join(" · "), REASON_KEPT))
}

/// Whether Claude Code marks why it asks as a warning: `decision_reason_type` says a safety check asks, or
/// `classifier_approvable` is false, which is a check that only you may approve. (`command_reason` and
/// `protected_file` are sent to Claude Code's VS Code panel alone, so they are not read.)
pub fn caution(request: &Value) -> bool {
    request["decision_reason_type"] == "safetyCheck" || request["classifier_approvable"] == false
}

/// `text` as one line of plain words: Claude Code's reasons can carry terminal colour codes.
pub fn unescaped(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' if chars.peek() == Some(&'[') => {
                chars.next();
                for end in chars.by_ref() {
                    if end.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

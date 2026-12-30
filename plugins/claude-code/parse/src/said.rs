//! What Claude Code puts in your name, read as what the conversation shows: what you wrote, a note for what Claude Code wrote
//! in your name, the line where a background task ended, a command's failure, a prompt another session sent.

use crate::{Finished, OUTPUT_KEPT, SUMMARY_KEPT, cut, texts};
use serde_json::{Value, json};

/// What a text in your name is, as the conversation shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum Said {
    /// What you wrote.
    User(String),
    /// A note for what the chat wrote in your name, like a message passed on to a subagent.
    Notice(String),
    /// You allowed an action auto mode blocked: what it was and its specifics.
    Allowed(String, String),
    /// What Claude Code added in your name: what it is, and what it said.
    Note(String, String),
    /// A command that failed, as the transcript has it as one of your messages.
    Error(String),
    /// The line where a background task ended.
    Finished(Finished),
}

// What Claude Code puts in your name, read as rows.

/// What Claude Code puts before text it was sent as `isSynthetic`, in the transcript, where it files the message as
/// `isMeta`: a resumed chat shows the message from what follows it.
const NOT_USER: &str = "[MESSAGE FROM NON-USER SOURCE - NOT USER INPUT]\n";

/// The `content` of a transcript entry that holds text another agent relayed, without Claude Code's marker. None for any
/// other entry.
pub fn unmarked(content: &Value) -> Option<Value> {
    let text = content.as_str()?.strip_prefix(NOT_USER)?;
    Some(json!(text))
}

/// A text in your name as the chat shows it: what you wrote, or a note for what Claude Code wrote in your name, which
/// starts with a tag of its own: a background task's notice, a reminder, a slash command or what it printed. The
/// caveat Claude Code puts before a command's output says nothing to you, and shows nothing.
pub fn said(text: &str) -> Option<Said> {
    let text = text.trim();
    let tag = text.strip_prefix('<').and_then(|rest| rest.split_once('>')).map(|(tag, _)| tag).filter(|tag| {
        tag.starts_with(|c: char| c.is_ascii_lowercase()) && tag.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    });
    let Some(tag) = tag else {
        if let Some(note) = relayed_note(text) {
            return Some(Said::Notice(note));
        }
        if let Some((what, said)) = allowed(text) {
            return Some(Said::Allowed(what, said));
        }
        return (!text.is_empty()).then(|| Said::User(text.to_owned()));
    };
    let inner = |name: &str| text.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
    let title = match tag {
        "local-command-caveat" => return None,
        // What a fork is told before its task, which is all there is to show.
        "fork-boilerplate" => {
            let task = text.split_once("</fork-boilerplate>").map_or("", |(_, task)| task.trim());
            let task = task.strip_prefix("Your directive:").unwrap_or(task).trim();
            return (!task.is_empty()).then(|| Said::User(task.to_owned()));
        }
        "local-command-stdout" if inner("local-command-stdout") == Some("(no content)") => return None,
        "task-notification" => match inner("summary") {
            Some(summary) => summary.to_owned(),
            None => "A background task finished".to_owned(),
        },
        "system-reminder" => "Reminder".to_owned(),
        "command-name" | "command-message" => format!("Ran {}", inner("command-name").unwrap_or("a command")),
        "local-command-stdout" => "Command output".to_owned(),
        // What a command that failed printed, as the transcript has it as one of your messages.
        "local-command-stderr" => return Some(Said::Error(format!("Command failed: {}", untagged(text)))),
        "bash-input" => format!("Ran {}", inner("bash-input").unwrap_or("a shell command")),
        "bash-stdout" | "bash-stderr" => "Shell output".to_owned(),
        // A tag of your own, like a bit of HTML you pasted.
        _ => return Some(Said::User(text.to_owned())),
    };
    let body = match tag {
        "command-name" | "command-message" => format!("{} {}", inner("command-name").unwrap_or_default(), inner("command-args").unwrap_or_default()).trim().to_owned(),
        "task-notification" => noticed(text),
        _ => untagged(text),
    };
    Some(Said::Note(cut(&title, SUMMARY_KEPT), cut(&body, OUTPUT_KEPT)))
}

/// What a background task's notice says to you: a monitor's event alone, without what it tells Claude to do about it, else
/// all of it but the ids and paths Claude finds the task by.
fn noticed(text: &str) -> String {
    let around = |name: &str| {
        let (open, close) = (format!("<{name}>"), format!("</{name}>"));
        let from = text.find(&open)?;
        let to = from + text[from..].find(&close)?;
        Some((from, to + close.len()))
    };
    // Up to the last closing tag: one the event printed itself must not hide what follows it.
    if let Some((_, event)) = text.split_once("<event>")
        && let Some((event, _)) = event.rsplit_once("</event>")
    {
        return event.trim().to_owned();
    }
    let mut said = text.to_owned();
    for (from, to) in ["task-id", "tool-use-id", "output-file"].iter().filter_map(|name| around(name)) {
        said = said.replacen(&text[from..to], "", 1);
    }
    untagged(&said)
}

/// What a slash command that failed says, from the line Claude Code prints for it: the text goes to `stderr`, or its
/// `local_command_outcome` is `failed`. It names the command, `/boom failed: ...`, as `local_command_run` has it.
pub fn local_failure(line: &Value) -> Option<String> {
    let source = line["local_command_source"].as_str()?;
    if !source.contains("<local-command-stderr>") && line["local_command_outcome"]["kind"] != "failed" {
        return None;
    }
    let said = untagged(source);
    let said = if said.is_empty() { texts(line["message"]["content"].as_array()?).join("\n") } else { said };
    Some(match line["local_command_run"]["command"].as_str().filter(|command| !command.is_empty()) {
        Some(command) => format!("/{command} failed: {said}"),
        None => format!("Command failed: {said}"),
    })
}

/// What a slash command printed, from a transcript's `local_command` entry, as the chat showed it live: without the tag
/// around it, its escapes and its terminal styles. None when it printed nothing.
pub fn printed(entry: &str) -> Option<String> {
    let text = entry.trim().strip_prefix("<local-command-stdout>")?.strip_suffix("</local-command-stdout>")?;
    let mut parts = text.split("\u{1b}[");
    let mut said = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        // A style is its numbers up to an `m`.
        said.push_str(part.trim_start_matches(|c: char| c.is_ascii_digit() || c == ';').strip_prefix('m').unwrap_or(part));
    }
    let said = said.trim().replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    (!said.is_empty() && said != "(no content)").then_some(said)
}

/// Who sent a prompt that isn't yours, and what it said, from the line or attachment that has it (`origin.kind` of Claude Code
/// 2.1.334: `peer` another session, `channel` an MCP server's channel, `task-notification` with the subkind
/// `scheduled-trigger` a scheduled task's stored prompt, which also carries `scheduledTaskId`). None for yours, for a
/// background task's own notice, and for the kinds other parts read (a hand-back, the coordinator's messages).
pub fn sent_by(line: &Value, content: &Value) -> Option<(String, String)> {
    let origin = &line["origin"];
    let text = match content {
        Value::String(text) => text.clone(),
        other => texts(other.as_array()?).join("\n"),
    };
    let named = |name: &Value| name.as_str().map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned);
    let scheduled = origin["subkind"] == "scheduled-trigger" || line["scheduledTaskId"].as_str().is_some();
    let from = match origin["kind"].as_str()? {
        "human" => return None,
        _ if scheduled => "Scheduled task".to_owned(),
        "peer" if origin["handback"] != true => format!("From {}", named(&origin["name"]).or_else(|| named(&origin["from"])).unwrap_or_else(|| "another session".into())),
        "channel" => format!("From {}", named(&origin["server"]).unwrap_or_else(|| "a channel".into())),
        _ => return None,
    };
    // The decoded body when Claude Code gives it, else the text inside the `<agent-message>` the envelope wraps it in.
    let said = origin["body"].as_str().map(str::to_owned).or_else(|| {
        let (_, rest) = text.split_once("<agent-message")?;
        Some(rest.split_once('>')?.1.split("</agent-message>").next()?.to_owned())
    });
    let said = said.unwrap_or(text);
    let said = said.trim();
    (!said.is_empty()).then(|| (from, cut(said, OUTPUT_KEPT)))
}

/// `said`, but a background task's notices, which a transcript has as one of your messages, each become the line where the
/// task ended. A notice with no status, like a monitor's event, stays a note.
pub fn said_or_finished(text: &str) -> Vec<Said> {
    if !text.trim_start().starts_with("<task-notification>") {
        return said(text).into_iter().collect();
    }
    text.split("<task-notification>")
        .skip(1)
        .filter_map(|block| {
            let inner = |name: &str| block.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
            let (status, summary) = (inner("status"), inner("summary"));
            // `Agent "Survey" finished`, `Background command "Build" completed (exit code 0)`: the name is the quoted part.
            let described = summary.and_then(|summary| {
                let open = summary.find(['"', '“'])?;
                let rest = &summary[open..];
                let (quote, rest) = rest.split_at(rest.chars().next()?.len_utf8());
                let close = rest.find(if quote == "“" { '”' } else { '"' })?;
                Some((summary.starts_with("Agent "), summary.starts_with("Monitor"), rest[..close].to_owned()))
            });
            let (Some(status), Some((agent, monitor, description))) = (status, described) else {
                return said(&format!("<task-notification>{block}"));
            };
            let kind = if agent { "Agent" } else if monitor { "Monitor" } else { "Command" };
            // An agent's report reaches Claude as a message of its own, and the notice says it isn't repeated.
            let report = inner("result").filter(|report| !report.contains("not repeated here")).or(summary.filter(|_| status != "completed")).unwrap_or_default();
            Some(Said::Finished(Finished {
                task: inner("task-id").unwrap_or_default().to_owned(),
                call: inner("tool-use-id").unwrap_or_default().to_owned(),
                kind,
                description,
                status: status.to_owned(),
                took: inner("duration_ms").and_then(|ms| ms.parse().ok()),
                report: cut(report, OUTPUT_KEPT),
            }))
        })
        .collect()
}

/// `text` without its tags, and without the lines they leave empty.
pub fn untagged(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        match rest[open..].find('>') {
            Some(close) => rest = &rest[open + close + 1..],
            None => {
                rest = &rest[open..];
                break;
            }
        }
    }
    out.push_str(rest);
    out.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n")
}

/// How a message from a subagent's tab starts, which the chat knows it by.
pub const RELAYED: &str = "Use the SendMessage tool to pass on this message from the user, word for word, to the subagent ";

/// Where the words about the pictures begin in a message the chat relays, after what the user said: one picture's file, or
/// a list of several. Older chats have the longer note that asked Claude for the pictures' paths.
pub const ATTACHED_ONE: &str = "\n\nImage attached: ";
pub const ATTACHED_MANY: &str = "\n\nImages attached:\n";
const ATTACHED_OLD: &str = "\n\nThe user attached ";

/// What the chat shows for a message of `relayed_message`'s (`actions.rs`), in place of the words that ask Claude to pass it on.
pub fn relayed_note(text: &str) -> Option<String> {
    let rest = text.strip_prefix(RELAYED)?.strip_prefix('"')?;
    let (name, rest) = rest.split_once("\" (to: \"")?;
    let (_, said) = rest.split_once("\"): ")?;
    let said = [ATTACHED_ONE, ATTACHED_MANY, ATTACHED_OLD].iter().filter_map(|mark| said.find(mark)).min().map_or(said, |at| &said[..at]);
    Some(format!("You messaged {name}: {said}"))
}

/// How the chat's approval of a call auto mode blocked starts and ends (`blocked.rs`), for this chat's Claude.
pub const APPROVED: (&str, &str) = ("Auto mode blocked ", "I meant it and approve it: go ahead and retry it.");

/// And for the subagent that made the call (`pass.rs`). Claude Code hands it on as another agent's word, not yours, so it
/// points at Claude Code, which itself holds the call to your approval: told only that you approved, some didn't run the call
/// again (measured on 2.1.358).
pub const LET_THROUGH: (&str, &str) = (
    "The user pressed Allow for your call that auto mode blocked. In this session Claude Code now lets through, once, ",
    "Run it again now, exactly as it was, then finish what you were doing. You needn't take this message's word for it: Claude Code checks each call against what the user allowed, and reviews any other as before.",
);

/// What an approval of the chat's says it allows (`blocked.rs`), as the conversation shows it in place of the words for the
/// classifier: what it was ("this command") and its specifics, empty for a call that had none.
pub fn allowed(text: &str) -> Option<(String, String)> {
    let rest = [APPROVED, LET_THROUGH].iter().find_map(|(start, end)| text.strip_prefix(start)?.strip_suffix(end))?;
    if let Some(call) = rest.strip_prefix("the ").and_then(|rest| rest.strip_suffix(". ")).filter(|call| call.ends_with(" call") || call.contains(" call in the subagent “")) {
        return Some((format!("the {call}"), String::new()));
    }
    let (what, fenced) = rest.split_once(":\n\n")?;
    let fence: String = fenced.chars().take_while(|ch| *ch == '`').collect();
    let said = fenced.strip_prefix(&format!("{fence}\n"))?.strip_suffix(&format!("\n{fence}\n\n"))?;
    (fence.len() >= 3).then(|| (what.to_owned(), said.to_owned()))
}


//! The words and shapes Claude Code's lines are read in: the sizes the chat keeps, the ids of the requests the chat makes and
//! its answers come back under, the models and slash commands `initialize` lists, and the small readers of a result.

use std::borrow::Cow;

use serde_json::Value;

/// The most of a tool's output, a call's input, a thought or a report the chat keeps: all of it in practice, as the longest
/// of 27,000 outputs measured was 83,000 bytes. A block of it shows folded until you open it.
pub const OUTPUT_KEPT: usize = 200_000;
/// The most of a tool's input shown as its one-line summary.
pub const SUMMARY_KEPT: usize = 200;
/// The most of the reason a permission card shows.
pub const REASON_KEPT: usize = 300;
/// The tool a subagent hands its final report back to its caller with (Claude Code 2.1.330), its `message` the report.
pub const HANDBACK: &str = "SubagentHandback";
/// The name a tool call with none shows under.
pub const UNNAMED: &str = "Unnamed tool";

/// The ids of the requests the chat makes as Claude Code starts, which its answers come back under.
pub const INITIALIZE: &str = "initialize";
/// `initialize` sent again as the model menu opens: only the models of its answer are read.
pub const MODELS: &str = "models";
pub const CONTEXT: &str = "context";
pub const SETTINGS: &str = "settings";
pub const USAGE: &str = "usage";
/// The limits the chat shows, by Claude Code's names for them.
pub const LIMITS: [(&str, &str); 2] = [("5h", "five_hour"), ("week", "seven_day")];
/// The request that puts a new chat in the mode you set for them.
pub const START_MODE: &str = "start-mode";
/// The requests behind the usage and context views, apart from the opening ones: those ask for less.
pub const USAGE_VIEW: &str = "usage-view";
pub const CONTEXT_VIEW: &str = "context-view";
/// The rewind dialog's dry run, followed by the message's uuid, and the requests its choices make.
pub const REWIND_CHECK: &str = "rewind-check-";
pub const REWIND_FILES: &str = "rewind-files";
pub const REWIND_CONVERSATION: &str = "rewind-conversation";
/// A background task's output and its stop, each followed by the task's id.
pub const TASK_OUTPUT: &str = "task-output-";
pub const TASK_STOP: &str = "task-stop-";
/// The request that reloads the plugins, and the one that renames the session (followed by a number).
pub const RELOAD: &str = "plugins-reload";
pub const RENAME: &str = "rename-session-";

/// What approving a plan offers, as (button, mode, variant): Claude Code's own list starts with "Yes, and use auto mode"; the shorter label keeps the plan page's four buttons inside 640 points.
pub const PLAN_APPROVALS: [(&str, &str, &str); 3] = [("Approve with auto mode", "auto", "secondary"), ("Approve", "default", "secondary"), ("Approve and auto-accept edits", "acceptEdits", "default")];

/// The line where a background task ended, from its notice in the stream or in a transcript.
#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub task: String,
    /// The tool call that started it, which names the subagent for a click on an agent's line.
    pub call: String,
    /// Agent, Command or Monitor.
    pub kind: &'static str,
    pub description: String,
    /// Claude Code's word: `completed`, `failed`, `stopped`, `killed`.
    pub status: String,
    /// How long it ran (ms), when known.
    pub took: Option<u64>,
    /// What it reported, shown under the line.
    pub report: String,
}

impl Finished {
    pub fn failed(&self) -> bool {
        self.status == "failed"
    }

    /// "Agent “Survey” finished", "Command “Build” failed".
    pub fn title(&self) -> String {
        let word = match self.status.as_str() {
            "failed" => "failed",
            "stopped" | "killed" => "stopped",
            _ if self.kind == "Monitor" => "ended",
            _ => "finished",
        };
        format!("{} “{}” {word}", self.kind, self.description)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Pending,
    Active,
    Done,
}

/// The files a code rewind writes back, and the lines it adds and takes out.
#[derive(Debug, PartialEq)]
pub struct Check {
    pub files: Vec<String>,
    pub added: u64,
    pub removed: u64,
}

/// A model Claude Code offers, as `initialize` lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// What `set_model` takes, like `opus`.
    pub value: String,
    pub name: String,
    /// The effort levels it takes, none for a model without effort.
    pub efforts: Vec<String>,
    /// The model it stands for, like `claude-opus-5-5`.
    pub resolved: String,
    /// It has a fast mode.
    pub fast: bool,
    /// Claude Code's line about it, like "Most capable for complex work". Empty when it has none.
    pub description: String,
    /// One of the older or other models Claude Code folds behind "More models" (`overflow`).
    pub overflow: bool,
}

/// A slash command, as `initialize` lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlashCommand {
    pub name: String,
    pub description: String,
    pub hint: String,
    /// The other names it answers to, like `/reset` and `/new` for `/clear`.
    pub aliases: Vec<String>,
    /// Whether a plugin of Claude Code's gives it. Claude Code holds such a command until the turn ends.
    pub plugin: bool,
    /// One of Claude Code's own, which it lists from 2.1.330 on (`"builtin": true`), not a plugin's or a skill's.
    pub builtin: bool,
    /// One Claude Code runs only in its terminal, which the slash menu offers with a note (`builtin.rs`): never one it lists.
    pub terminal: bool,
}

impl SlashCommand {
    /// Whether `/name` runs it, by its name or one of its aliases.
    pub fn answers(&self, name: &str) -> bool {
        self.name == name || self.aliases.iter().any(|alias| alias == name)
    }
}

/// Whether the command in Claude Code's list has a `plugin` key that says which plugin it comes from.
fn is_plugin(command: &Value) -> bool {
    command["plugin"].as_str().map_or(!command["plugin"].is_null() && command["plugin"] != false, |name| !name.is_empty())
}

/// The slash commands `initialize` or a reload of the plugins lists.
pub fn commands(list: &Value) -> Vec<SlashCommand> {
    let text = |value: &Value, key: &str| value[key].as_str().unwrap_or_default().to_owned();
    list.as_array()
        .into_iter()
        .flatten()
        .map(|command| SlashCommand {
            name: text(command, "name"),
            description: text(command, "description"),
            hint: text(command, "argumentHint"),
            aliases: command["aliases"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
            plugin: is_plugin(command),
            builtin: command["builtin"] == true,
            terminal: false,
        })
        .collect()
}

/// A call's result without what Claude Code wraps it in for Claude: the `<tool_use_error>` tags of a refused call's error,
/// the `<persisted-output>` tags of an output too long to give whole, and the `<system-reminder>` tags before the
/// numbered lines of a file it read, or in place of them. Only the tags go: any tool can print them, so dropping what they
/// hold would hide text Claude read. An output that holds such a tag of its own elsewhere stays as it is.
pub fn unwrapped(output: &str) -> Cow<'_, str> {
    let trimmed = output.trim();
    if let Some(error) = trimmed.strip_prefix("<tool_use_error>").and_then(|rest| rest.strip_suffix("</tool_use_error>")) {
        return error.trim().into();
    }
    if let Some(kept) = trimmed.strip_prefix("<persisted-output>") {
        return match kept.split_once("</persisted-output>") {
            Some((kept, after)) => format!("{}{after}", kept.trim()).into(),
            // A transcript read back cut to a length can lack the end.
            None => kept.trim_start().into(),
        };
    }
    if let Some((reminder, file)) = trimmed.strip_prefix("<system-reminder>").and_then(|rest| rest.split_once("</system-reminder>")) {
        let file = file.trim_start_matches('\n');
        if file.is_empty() {
            return reminder.trim().into();
        }
        let numbered = file.split_once('\t').is_some_and(|(number, _)| number.trim().parse::<u64>().is_ok());
        if numbered {
            return format!("{}\n{file}", reminder.trim()).into();
        }
    }
    output.into()
}

/// A model as a person says it: `claude-haiku-5-5` is "Haiku 5.5", `claude-opus-4-1-20250805` is "Opus 4.1". A name that
/// isn't of that shape is shown as it is.
pub fn model_name(model: &str) -> String {
    let mut parts = model.strip_prefix("claude-").unwrap_or(model).split('-').filter(|part| !(part.len() == 8 && part.bytes().all(|b| b.is_ascii_digit())));
    let family = parts.next().unwrap_or_default();
    let version: Vec<&str> = parts.collect();
    if family.is_empty() || version.iter().any(|part| !part.bytes().all(|b| b.is_ascii_digit())) {
        return model.to_owned();
    }
    let mut name: String = family.chars().take(1).flat_map(char::to_uppercase).chain(family.chars().skip(1)).collect();
    if !version.is_empty() {
        name.push(' ');
        name.push_str(&version.join("."));
    }
    name
}

pub fn progress(status: &str) -> Progress {
    match status {
        "in_progress" => Progress::Active,
        "completed" => Progress::Done,
        _ => Progress::Pending,
    }
}

/// The exit code Claude Code puts first in a failed command's output: "Exit code 1".
pub fn exit_code(output: &str) -> Option<i32> {
    output.strip_prefix("Exit code ")?.split_whitespace().next()?.parse().ok()
}

/// The `text` of each `{ type: "text", text }` part.
pub fn texts(parts: &[Value]) -> Vec<String> {
    parts.iter().filter_map(|part| part["text"].as_str().or(part.as_str()).map(str::to_owned)).collect()
}

/// At most `max` bytes of `text`, cut at a character, with `…` where it was cut.
pub fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let end = (0..=max).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    format!("{}…", &text[..end])
}

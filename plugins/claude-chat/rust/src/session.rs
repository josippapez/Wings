//! A Claude Code session as the chat shows it, built from the lines `claude -p --output-format stream-json` prints, and
//! from the entries of its transcript when an earlier session is resumed. The two share their `user` and `assistant`
//! shapes.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};
use wings_plugin::format::parse_time;

use crate::{
    actions::Ops,
    edits::Edits,
    elicitation::Elicitation,
    images,
    commands::Commands,
    notices,
    plugins::{self, Plugins},
    setup::Setup,
    spend::{Meter, Spend},
    usage::{ContextDetail, Panel, Usage},
};

/// The most of a tool's output the chat keeps. A whole file read or a long build log is more than anyone reads in a card.
pub(crate) const OUTPUT_KEPT: usize = 4000;
/// The most of a tool's input shown as its one-line summary.
const SUMMARY_KEPT: usize = 200;
/// The most of what a tool would do that a permission card shows, and of the reason. Past the first, the card can't be
/// allowed: you would approve what you can't read. It is what one `Code` node holds in Wings (400,000 characters: bytes
/// here, so never more), so a long Write or script is read whole.
pub(crate) const ASK_KEPT: usize = 400_000;
const REASON_KEPT: usize = 300;
/// The most lines of an edit's diff the chat keeps, and the most of a written file's start.
const DIFF_KEPT: usize = 40;
const WRITE_KEPT: usize = 40;
/// The most items kept of each subagent's own transcript: a subagent that searches a repository makes hundreds of tool
/// calls, and its own tab reads them from its transcript. Older ones go.
pub const SUBAGENT_KEPT: usize = 200;
/// How many entries of a session read back the chat asks for: the most the host gives with the strings cut.
pub const HISTORY_ALL: u32 = 10_000;
/// What the line at the top of a session read back in part says.
pub const EARLIER_NOT_LOADED: &str = "Earlier messages aren't loaded";
/// The tool a subagent hands its final report back to its caller with (Claude Code 2.1.330), its `message` the report.
const HANDBACK: &str = "SubagentHandback";
/// The name a tool call with none shows under.
pub const UNNAMED: &str = "Unnamed tool";

#[derive(Debug, PartialEq)]
pub enum Item {
    /// What you sent.
    User(String),
    /// What you sent with pictures: the text, which may be empty, and the ids of the pictures (`images.rs`). Their data
    /// stays out of the item, as it is large and only Claude Code and Wings need it.
    UserImages(String, Vec<String>),
    /// What Claude wrote, as Markdown.
    Text(String),
    /// Pictures in Claude's own content, by id.
    Images(Vec<String>),
    Tool(Tool),
    /// Claude asks before using a tool.
    Ask(Ask),
    /// Something went wrong, as Claude Code said it.
    Error(String),
    /// A command you ran from the message box with `!`, kept separate from Claude's tool calls.
    Shell(Tool),
    /// You stopped the turn.
    Stopped,
    /// What Claude Code added to the conversation in your name, like a background task's notice: what it is, and
    /// what it said.
    Note(String, String),
    /// A background agent, command or monitor ended.
    Finished(Finished),
    /// A turn ended as it should, after this many milliseconds of work, and what it spent.
    Worked(u64, Spend),
    /// A line across the conversation, like the one where it was compacted.
    Divider(String),
    /// A short note from Claude Code, like a retry that failed or a model it switched to.
    Notice(String),
    /// You allowed an action auto mode blocked (`blocked.rs`): what it was ("this command") and its specifics, the
    /// command or the address, which may be empty.
    Allowed(String, String),
    /// What Claude thought before it answered, as its summary, and how long it took (ms, 0 when unknown).
    Thought(String, u64),
    /// A subagent's final report to this chat, whole.
    Report(Report),
}

/// A subagent's hand-back (`origin.handback` on a message Claude Code adds in the session's name): who sent it, the report
/// as Markdown and the note Claude Code flags it with, which is shown above the report and never folded.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The subagent's id, which its tab opens by.
    pub from: String,
    /// What Claude Code calls it (its agent type), for when nothing better names it.
    pub name: String,
    pub text: String,
    /// Claude Code's warning about the report, like a security warning, when it flagged one.
    pub note: Option<String>,
    /// The call that handed it back, which tells a report read twice from two.
    pub call: String,
}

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

#[derive(Debug, PartialEq)]
pub struct Tool {
    pub id: String,
    pub name: String,
    pub summary: String,
    /// What it printed, once it has, and whether it failed.
    pub output: Option<(String, bool)>,
    /// What its input says beyond the summary, by kind of tool.
    pub detail: Detail,
    /// Its input whole, which its row's hover and its opened fold show.
    pub input: Input,
    /// The pictures it gave back (a Read of an image, a screenshot, an MCP tool), by id.
    pub images: Vec<String>,
}

/// A tool call's input as the summary leaves it out: its one line is cut at the first line break and at 200 characters,
/// and says one field.
#[derive(Debug, Default, PartialEq)]
pub struct Input {
    /// The field the summary is made from, all of it, when the summary cuts it: empty when the summary is all of it.
    pub whole: String,
    /// Its other fields as (name, value), a text as it is and anything else as JSON. None for a call whose fold already
    /// shows what its input does: an edit's change, a file written, a file read, the checklist.
    pub fields: Vec<(String, String)>,
}

impl Input {
    /// Whether an opened call has more of its input to show than its row says.
    pub fn says_more(&self) -> bool {
        !self.whole.is_empty() || !self.fields.is_empty()
    }
}

/// What a tool call's input holds that its one-line summary doesn't.
#[derive(Debug, PartialEq)]
pub enum Detail {
    Plain,
    /// An edit: the lines it takes out and puts in.
    Diff(Diff),
    /// A file written: how many lines, and the first of them.
    Write { lines: usize, head: Vec<String> },
    /// A shell command, whole.
    Command(String),
    /// A file read, and which of its lines when the call says.
    Read(Option<String>),
    /// A Grep or a Glob: its count comes from what it printed.
    Search,
    /// What /code-review reports (`findings.rs`), shown as a card.
    Findings(crate::findings::Findings),
    /// What `SendUserFile` shares (`shared_files.rs`), shown as its own block.
    Shared(crate::shared_files::Shared),
    /// Claude's browser opened or went to this address (empty for a call that gave none, as a reload): shown as its own line, or as
    /// the card that docks its tab (`browsing.rs`).
    Browsed(String),
}

/// The calls of Browser's tools that load a page, by the name Claude Code gives them.
pub const BROWSE_TOOLS: [&str; 2] = ["mcp__wings__browser__open", "mcp__wings__browser__navigate"];

/// The lines an Edit or MultiEdit changes, as `(added, text)`, cut at `DIFF_KEPT`.
#[derive(Debug, Default, PartialEq)]
pub struct Diff {
    pub added: usize,
    pub removed: usize,
    pub lines: Vec<(bool, String)>,
    /// The lines past the ones kept.
    pub more: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Progress {
    Pending,
    Active,
    Done,
}

/// One entry of Claude's checklist: from TodoWrite, or from the task tools.
#[derive(Debug, Clone, PartialEq)]
pub struct Todo {
    pub id: String,
    pub text: String,
    /// What it reads as while it is being done, like "Running the tests".
    pub active: String,
    pub progress: Progress,
}

#[derive(Debug, PartialEq)]
pub struct Ask {
    pub request: String,
    pub tool: String,
    pub summary: String,
    /// What the tool is asked to do, in full, as the card shows it.
    pub detail: String,
    /// The detail was too long to show whole.
    pub cut_short: bool,
    /// Why Claude Code asks, in its own words: the request's title, description and reason.
    pub reason: Option<String>,
    /// Claude Code marks the reason as a warning: a safety check stands behind it, or one that only you can approve.
    pub caution: bool,
    /// The permission rules "Always allow" adds. None when Claude Code offers none, or says not to offer them.
    pub suggestions: Vec<Value>,
    pub input: Value,
    /// The change an Edit, MultiEdit or Write asks for, as a diff against the file on disk, once it is read.
    pub preview: crate::diff_preview::Peek,
    /// When it was asked (ms), which the card counts its wait from.
    pub asked: u64,
    /// Allowed or denied, once you have said, or once Claude Code withdrew the question (shown as denied).
    pub answer: Option<bool>,
}

/// A message of yours Claude Code holds until it has finished what it is doing.
#[derive(Debug, Clone, PartialEq)]
pub struct Queued {
    /// What Claude Code knows it by, for cancelling it and for recognising it when it is read.
    pub uuid: String,
    pub text: String,
    /// The pictures sent with it, as (media type, base64), kept in case it is sent again.
    pub images: Vec<(String, String)>,
    /// Text another agent wrote (`relayed`), which it is sent again as, not as one of yours.
    pub relayed: bool,
}

/// One of your messages: the item it is, and the uuid Claude Code knows it by, which a rewind names.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    pub at: usize,
    pub uuid: String,
    /// The transcript entry it follows, for one read from the transcript.
    pub(crate) parent: Option<String>,
}

/// A tool call whose input is still streaming in: the tool, and as much of its path as the partial JSON has said.
#[derive(Debug, Default, PartialEq)]
pub struct Writing {
    pub tool: String,
    /// The input read so far, until the path is found or `WRITING_KEPT`.
    json: String,
    pub path: Option<String>,
}

/// How much of a streaming input is searched for the path: it comes first in the tools that name one.
const WRITING_KEPT: usize = 2_000;

impl Writing {
    /// Takes in the next piece of the input's JSON. Nothing is kept once the path is known or the cap is hit, so a large
    /// write costs no more than a small one.
    fn push(&mut self, piece: &str) {
        if self.path.is_some() || self.json.len() >= WRITING_KEPT {
            return;
        }
        self.json.push_str(piece);
        self.path = ["file_path", "notebook_path", "path"].iter().find_map(|key| {
            let (_, rest) = self.json.split_once(&format!("\"{key}\""))?;
            let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
            // The closing quote may not have come yet.
            let mut end = None;
            let mut escaped = false;
            for (at, c) in rest.char_indices() {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, '\\') => escaped = true,
                    (false, '"') => {
                        end = Some(at);
                        break;
                    }
                    _ => {}
                }
            }
            let raw = &rest[..end?];
            Some(serde_json::from_str::<String>(&format!("\"{raw}\"")).unwrap_or_else(|_| raw.to_owned()))
        });
        if self.path.is_some() {
            self.json = String::new();
        }
    }

    #[cfg(test)]
    fn json_len(&self) -> usize {
        self.json.len()
    }

    /// What the line under the conversation says: "Writing app.rs", "Editing a file", "Writing a command".
    pub fn label(&self) -> String {
        let file = self.path.as_deref().map(|path| path.rsplit('/').next().unwrap_or(path));
        let of = |verb: &str| match file {
            Some(file) => format!("{verb} {file}"),
            None => format!("{verb} a file"),
        };
        match self.tool.as_str() {
            "Write" => of("Writing"),
            "Edit" | "MultiEdit" | "NotebookEdit" => of("Editing"),
            "Read" => of("Reading"),
            "Bash" => "Writing a command".into(),
            "Grep" | "Glob" => "Writing a search".into(),
            "Task" | "Agent" => "Writing a task for a subagent".into(),
            tool => doing(tool, ""),
        }
    }
}

/// The rewind dialog, while it is open: the message it goes back to before.
#[derive(Debug, PartialEq)]
pub struct Rewind {
    pub uuid: String,
    pub text: String,
    /// What restoring the code would change, from the dry run, or why it can't. None until Claude Code answers.
    pub check: Option<Result<Check, String>>,
    /// The requests the choice made are waiting for.
    pub waiting: Vec<&'static str>,
    pub error: Option<String>,
}

/// The files a code rewind writes back, and the lines it adds and takes out.
#[derive(Debug, PartialEq)]
pub struct Check {
    pub files: Vec<String>,
    pub added: u64,
    pub removed: u64,
}

/// What a rewind restores, as Claude Code's own `/rewind` offers it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Restore {
    Both,
    Conversation,
    Code,
}

/// A task Claude Code runs in the background for the session: a command started with `run_in_background`, a monitor, or
/// a subagent sent there.
#[derive(Debug, PartialEq)]
pub struct Task {
    pub id: String,
    /// Claude Code's `task_type`, like `local_bash`.
    pub kind: String,
    pub description: String,
    /// The id of the tool call that started it, once Claude Code says (`task_started`).
    pub call: String,
    /// When the chat first heard of it (ms).
    pub started: u64,
    /// How it ended, in Claude Code's word (`completed`, `failed`, `stopped`, `killed`), once it has.
    pub ended: Option<String>,
    /// When the chat heard it end (ms).
    pub ended_at: u64,
    /// You asked to stop it, and it hasn't ended yet.
    pub stopping: bool,
    /// The end of what it printed, as last read.
    pub output: Option<Output>,
    /// Why the last stop or read failed.
    pub error: Option<String>,
    /// Claude Code's `ambient`: not part of the session's work (its own housekeeping, live-update watchers), so it stays
    /// out of the counts that say something is running.
    pub ambient: bool,
}

impl Task {
    /// Whether it counts as something running in this chat: still going, and part of the session's work.
    pub fn active(&self) -> bool {
        self.ended.is_none() && !self.ambient
    }

    /// Claude Code reads what a shell or a monitor printed, not a subagent.
    pub fn has_output(&self) -> bool {
        self.kind == "local_bash" || self.kind.starts_with("monitor")
    }
}

/// The end of what a task printed: at most its last 8 KiB, and how big the whole is.
#[derive(Debug, PartialEq)]
pub struct Output {
    pub text: String,
    pub bytes: u64,
    pub truncated: bool,
}

/// The input field of a tool's ask that a card lets you edit before allowing: a command, a file's new content, the text
/// an edit puts in.
pub fn edit_key(tool: &str) -> Option<&'static str> {
    match tool {
        "Bash" => Some("command"),
        "Write" => Some("content"),
        "Edit" => Some("new_string"),
        _ => None,
    }
}

/// An option's preview, when it has one with something in it.
pub fn option_preview(option: &Value) -> Option<&str> {
    option["preview"].as_str().filter(|preview| !preview.trim().is_empty())
}

/// What you have picked and typed on a card that isn't answered yet.
#[derive(Debug, Default)]
pub struct Draft {
    /// The words for Claude when you deny, or keep planning.
    pub feedback: String,
    /// The proposed text while you edit it before allowing (`edit_key`). None when you are not editing.
    pub edit: Option<String>,
    /// The options picked, as (question, option) places.
    picked: HashSet<(usize, usize)>,
    /// The "Other" text of each question.
    other: HashMap<usize, String>,
    /// The questions whose "Something else" row is picked, which shows its text field.
    other_open: HashSet<usize>,
    /// The question shown, when several are asked one at a time.
    pub step: usize,
    /// What you typed for Claude beside each question's answer, which goes back as its annotation's notes.
    notes: HashMap<usize, String>,
    /// The option of each question whose preview shows: the last one you clicked.
    focus: HashMap<usize, usize>,
}

impl Draft {
    pub fn is_picked(&self, question: usize, option: usize) -> bool {
        self.picked.contains(&(question, option))
    }

    /// Whether the "Something else" row of the question is picked: opened, or holding text.
    pub fn other_picked(&self, question: usize) -> bool {
        self.other_open.contains(&question) || !self.other(question).trim().is_empty()
    }

    /// Picks the "Something else" row, or takes it back (and its text). A question that takes one answer drops its options.
    pub fn toggle_other(&mut self, question: usize, multi: bool) {
        if self.other_picked(question) {
            self.other_open.remove(&question);
            self.other.remove(&question);
            return;
        }
        if !multi {
            self.picked.retain(|(q, _)| *q != question);
        }
        self.other_open.insert(question);
    }

    pub fn other(&self, question: usize) -> &str {
        self.other.get(&question).map_or("", String::as_str)
    }

    /// Picks the option, or takes it back. A question that takes one answer holds one option, and not the other text.
    pub fn toggle(&mut self, question: usize, option: usize, multi: bool) {
        self.focus.insert(question, option);
        if self.picked.remove(&(question, option)) {
            return;
        }
        if !multi {
            self.picked.retain(|(q, _)| *q != question);
            self.other.remove(&question);
            self.other_open.remove(&question);
        }
        self.picked.insert((question, option));
    }

    pub fn set_other(&mut self, question: usize, text: String, multi: bool) {
        if !multi && !text.trim().is_empty() {
            self.picked.retain(|(q, _)| *q != question);
        }
        self.other.insert(question, text);
    }

    pub fn notes(&self, question: usize) -> &str {
        self.notes.get(&question).map_or("", String::as_str)
    }

    pub fn set_notes(&mut self, question: usize, text: String) {
        self.notes.insert(question, text);
    }

    /// The option of `question` whose preview shows: the one you clicked last (None when it has no preview, so another's
    /// isn't shown for it), before any click the first with a preview. None for a question that has none (`preview` is
    /// only sent when Claude Code asked for previews).
    pub fn previewed(&self, question: usize, options: &[wings_plugin::session_provider::QuestionOption]) -> Option<usize> {
        let has = |o: &usize| options.get(*o).is_some_and(|option| option.preview.is_some());
        match self.focus.get(&question) {
            Some(o) => Some(*o).filter(has),
            None => (0..options.len()).find(has),
        }
    }

    /// The annotations that go back with the answers, by question text: the preview of the option picked (a question of
    /// one answer) and your notes. A question with neither has no entry.
    pub fn annotations(&self, questions: &Value) -> Map<String, Value> {
        let mut annotations = Map::new();
        for (q, question) in questions.as_array().into_iter().flatten().enumerate() {
            let options = question["options"].as_array().map(Vec::as_slice).unwrap_or_default();
            let mut note = Map::new();
            let picked = (0..options.len()).find(|o| self.is_picked(q, *o)).filter(|_| question["multiSelect"] != true);
            if let Some(preview) = picked.and_then(|o| option_preview(&options[o])) {
                note.insert("preview".into(), preview.into());
            }
            let notes = self.notes(q).trim();
            if !notes.is_empty() {
                note.insert("notes".into(), notes.into());
            }
            if !note.is_empty() {
                annotations.insert(question["question"].as_str().unwrap_or_default().to_owned(), Value::Object(note));
            }
        }
        annotations
    }

    /// Whether question `question` has an option picked or other text.
    pub fn has_answer(&self, question: usize) -> bool {
        self.picked.iter().any(|(q, _)| *q == question) || !self.other(question).trim().is_empty()
    }

    /// Each question's answer, by its text: the labels picked, then the other text, joined by commas. None while a
    /// question has none.
    pub fn answers(&self, questions: &Value) -> Option<Map<String, Value>> {
        let mut answers = Map::new();
        for (q, question) in questions.as_array()?.iter().enumerate() {
            let mut said: Vec<String> = question["options"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(o, _)| self.is_picked(q, *o))
                .filter_map(|(_, option)| option["label"].as_str().map(str::to_owned))
                .collect();
            said.extend(Some(self.other(q).trim().to_owned()).filter(|other| !other.is_empty()));
            if said.is_empty() {
                return None;
            }
            answers.insert(question["question"].as_str().unwrap_or_default().to_owned(), Value::String(said.join(", ")));
        }
        Some(answers)
    }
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

/// The permission modes Claude Code runs in, as `set_permission_mode` takes them, with what the chat calls them.
pub const MODES: [(&str, &str); 4] = [("default", "Ask first"), ("acceptEdits", "Accept edits"), ("plan", "Plan"), ("auto", "Auto")];

/// What approving a plan offers, as (button, mode, variant): Claude Code's own list starts with "Yes, and use auto mode"; the shorter label keeps the plan page's four buttons inside 640 points.
pub const PLAN_APPROVALS: [(&str, &str, &str); 3] = [("Approve with auto mode", "auto", "secondary"), ("Approve", "default", "secondary"), ("Approve and auto-accept edits", "acceptEdits", "default")];

/// The ids of the requests the chat makes as Claude Code starts, which its answers come back under.
pub const INITIALIZE: &str = "initialize";
pub const CONTEXT: &str = "context";
pub const SETTINGS: &str = "settings";
pub const USAGE: &str = "usage";
/// The limits the chat shows, by Claude Code's names for them.
const LIMITS: [(&str, &str); 2] = [("5h", "five_hour"), ("week", "seven_day")];
/// The request that puts a new chat in the mode you set for them.
pub const START_MODE: &str = "start-mode";
/// The requests behind the usage and context views, apart from the opening ones: those ask for less.
pub const USAGE_VIEW: &str = "usage-view";
pub const CONTEXT_VIEW: &str = "context-view";
/// The opening request that has Claude Code keep the checkpoints a code rewind restores.
const CHECKPOINTS: &str = "checkpoints";
/// The opening request that has Claude Code send the text of its thinking.
const THINKING: &str = "thinking-display";
/// The rewind dialog's dry run, followed by the message's uuid, and the requests its choices make.
pub const REWIND_CHECK: &str = "rewind-check-";
pub const REWIND_FILES: &str = "rewind-files";
pub const REWIND_CONVERSATION: &str = "rewind-conversation";
/// A background task's output and its stop, each followed by the task's id.
pub const TASK_OUTPUT: &str = "task-output-";
pub const TASK_STOP: &str = "task-stop-";

#[derive(Debug, Default)]
pub struct Session {
    /// When each reply of Claude's and each report was done (ms since the epoch), by its place in `items`.
    done: HashMap<usize, u64>,
    /// Where the agent's message is that the blocks heard belong to, for their items' ids.
    blocks: claude_in::Blocks,
    /// What auto mode blocked in this chat, for "Allow and retry" (`blocked.rs`).
    pub blocked: Vec<crate::blocked::Blocked>,
    /// Every call Claude Code refused on this session, for the side panel's Blocked (`refused.rs`).
    pub refusals: Vec<crate::refused::Refusal>,
    /// Whether this chat is on claude.ai and in the Claude app too.
    pub remote: crate::remote::Remote,
    pub items: Vec<Item>,
    /// The calls the transcript this start of Claude Code resumed holds without a result: the process that ran them is
    /// gone, so no result will come (`stop_replayed`).
    pub interrupted: HashSet<String>,
    /// The Skill calls whose skill an MCP server served, as their results say (`fromMcpServer`).
    pub mcp_skills: HashSet<String>,
    /// Claude's text of the message it is writing now, before the whole message comes.
    pub live: String,
    /// Claude is thinking before it writes.
    pub thinking: bool,
    /// The tool call Claude is writing the input of, from its first stream event until the block stops (`Writing`).
    pub writing: Option<Writing>,
    pub id: Option<String>,
    /// The session id Claude Code names on its first lines, before its `init` and before anything is saved under it: `id` isn't
    /// set from it, as it then can't resume or open it in a terminal.
    pub announced: Option<String>,
    /// The model the session runs on, as Claude Code names it (`claude-opus-5-5`) or as it was picked (`opus`).
    pub model: Option<String>,
    /// The effort picked in the chat.
    pub effort: Option<String>,
    /// The effort your settings give each model by its full name (`modelSettings`), and the one for the rest.
    model_efforts: Vec<(String, String)>,
    default_effort: Option<String>,
    /// The effort Claude Code applies to the next message, for the model it named then (`get_settings`'s `applied`):
    /// none for a model without effort.
    applied_effort: Option<(String, Option<String>)>,
    /// The effort each model starts on in Claude Code when nothing sets one (its "(default)"), by full name: only those it
    /// has applied while your settings and the chat set none, as Claude Code doesn't say it otherwise.
    model_defaults: Vec<(String, String)>,
    /// How much of your plan's limits is used: ("5h", percent, when it resets in milliseconds) and the week's.
    pub limits: Vec<(&'static str, u64, Option<f64>)>,
    /// Claude Code has answered what the limits are, with them or without: until then the panel shows them loading.
    pub limits_answered: bool,
    /// When the account's login ends for good, as the last result that knew said it: a few days before it, at worst
    /// (`signin::ending_line`).
    pub login_ends: Option<f64>,
    /// The windows the chat stopped Claude's turn for near the limit, each once (`plan_limit::stop_for`).
    pub limit_stops: Vec<crate::plan_limit::Stopped>,
    /// The permission mode, one of `MODES`' or another Claude Code has.
    pub mode: Option<String>,
    /// The mode the opening input asked for, which `mode` shows once Claude Code has accepted it.
    pub start_mode: Option<String>,
    pub models: Vec<Model>,
    pub commands: Vec<SlashCommand>,
    /// The tokens in the context window after the last message, and how many it holds.
    pub context: Option<(u64, u64)>,
    /// What the usage and context views show, once Claude Code has answered, or why it couldn't.
    pub usage_view: Option<Usage>,
    pub context_view: Option<ContextDetail>,
    pub view_error: Option<String>,
    /// What the plugins dialog shows, and the toggles in it.
    pub plugins: Plugins,
    /// The /hooks, /memory or /permissions dialog, while it is open, and what Claude Code answered its reads.
    pub setup: Setup,
    /// A turn is running: one is open (its first `requesting` status to its `result`), or a message Claude Code holds
    /// is not finished. Claude Code prints `session_state_changed` only when an environment variable asks for it, which
    /// Wings can't set, so this is worked out from the turn's own lines (`settle`). A turn can start with no message of
    /// yours, when a background task ends, and a message sent while one runs starts the next at once.
    pub working: bool,
    /// A call that can change files (an edit, a command, a subagent) ended, or the code was restored, since the chat last
    /// counted the changes.
    pub files_touched: bool,
    /// Claude Code answered a request for the plan's usage since the chat last reported it to Wings.
    pub usage_heard: bool,
    /// Between a turn's first `requesting` status and its `result`.
    turn_open: bool,
    /// The uuids of messages Claude Code has queued or started and not yet finished, from `command_lifecycle`.
    lifecycle: Vec<String>,
    /// Messages sent while Claude works, in the order Claude Code reads them, until it echoes each as read.
    pub queued: Vec<Queued>,
    /// What to tell you, as (title, body), for the chat to show when you aren't looking. At most one of each kind a turn.
    pub alerts: Vec<(String, String)>,
    /// Claude Code prints `session_state_changed`, so `working` follows it. It prints them only when asked to by an
    /// environment variable Wings can't set, so this is how the chat knows it may rely on them.
    reports_state: bool,
    pub(crate) asked_you: bool,
    /// The turn ended on an error a second try can get past (`retry.rs`), so the error shows Try again.
    pub retryable: bool,
    /// When each call was made, by id (ms since the epoch), from its message's timestamp: the calls whose time is known so far.
    called: std::collections::HashMap<String, f64>,
    /// How long each finished call ran, in ms, by id. A call you were asked about, or a background command, is not here.
    pub ran: std::collections::HashMap<String, u64>,
    /// What the session has cost so far, in US dollars.
    pub cost: f64,
    /// The tokens of the turn under way, how far each subagent has got, and the prompt cache's clock (`spend.rs`).
    pub meter: Meter,
    /// Claude's checklist as it stands now.
    pub todos: Vec<Todo>,
    /// The session as its `wings.session.v1` frames make it, from the same lines: the view's surfaces draw from it as they
    /// move onto it, the checklist first.
    #[cfg(any(feature = "chat", test))]
    frames: frames::Frames,
    #[cfg(any(feature = "chat", test))]
    pub conversation: crate::conversation::Conversation,
    /// The conversation's item each message and reply of `items` is, by its place there (`Rows`): what the view draws them
    /// from. Only the session's own, as a subagent's lines make no frames.
    rows: HashMap<usize, String>,
    /// The items the frames of the line being heard made, which the rows it adds take as theirs, in order, by kind, and
    /// the first place in `items` the line changed.
    fresh: Vec<(Row, String)>,
    named_from: usize,
    /// The kinds of row a line was read apart for (`name_rows`): their rows from then on draw from the session.
    apart: Vec<Row>,
    /// TaskCreate calls waiting for their result, which names the task's number: the call's id, its subject and its
    /// active form.
    creating: Vec<(String, String, String)>,
    /// You asked Claude to stop, and the turn hasn't ended yet.
    stopping: bool,
    /// What each subagent said and did, by the id of the tool call that started it, from the lines that carry it as their
    /// `parent_tool_use_id`. Each is a session of its own, so it is drawn with the same code as this one.
    pub subagents: HashMap<String, Session>,
    /// Claude Code's ids for the subagents, which their tabs and SendMessage name them by (`subagents.rs`).
    pub agents: crate::subagents::Agents,
    /// The time (ms) of the line being heard, which the page sets before each, as a session has no clock of its own.
    pub now: u64,
    /// When a subagent's first and last line came (ms), for how long it ran.
    pub started: u64,
    pub last: u64,
    /// The next message Claude Code predicts you will send, after a turn. Claude Code leaves it out when you turned
    /// prompt suggestions off in its settings.
    pub suggestion: Option<String>,
    /// The model named on the last message of Claude's heard, like `claude-haiku-5-5`.
    pub reported_model: Option<String>,
    /// Your messages Claude Code knows by a uuid, oldest first.
    pub prompts: Vec<Prompt>,
    /// The rewind dialog, while it is open.
    pub rewind: Option<Rewind>,
    /// What a rewound conversation gives back to the message box: the message it went back before, to edit and send.
    pub restored: Option<String>,
    /// The background tasks heard of, running or ended, in the order they started.
    pub tasks: Vec<Task>,
    /// The goal `/goal` set, while Claude Code works to meet it (`goal.rs`).
    pub goal: Option<crate::goal::Goal>,
    /// The scheduled tasks and the wakeup this chat's Claude set (`scheduled.rs`).
    pub scheduled: crate::scheduled::Scheduled,
    /// The plans Claude proposed with ExitPlanMode, which stay readable and commentable after the answer (`plan_doc.rs`).
    pub plans: crate::plan_doc::Plans,
    /// The claude.ai artifacts the chat made or linked to (`artifact.rs`).
    pub artifacts: crate::artifact::Artifacts,
    /// Fast mode and the output style.
    pub options: crate::composer::Options,
    /// What Claude Code says it is doing beyond a tool call, like compacting or retrying a request, for the status line.
    pub status: Option<String>,
    /// The session's name, as Claude Code last said it (`/rename`, or the one it gave).
    pub title: Option<String>,
    /// The title is one you gave the session, which the one Claude Code makes up doesn't replace.
    pub titled: bool,
    /// The conversation was cleared (`/clear`, `/new`, `/reset`), which the page reads once to drop what it kept of it.
    pub cleared: bool,
    /// The hand-backs already shown (their call, else their text), which stay known when a rewind or a clear takes their
    /// item away, so a transcript read again doesn't bring them back.
    pub reports_seen: Vec<String>,
    /// Claude Code stopped sending the effort with each turn (`per_turn_effort_changed`), so changing it rewrites the
    /// prompt cache. Its notice is shown once until an `init` turns it back on.
    pub effort_rewrites_cache: bool,
    /// When the thinking block being streamed began (ms), for how long the thought took.
    pub thought_since: u64,
    /// The dialogs and answers of `/status`, `/export` and `/btw`.
    pub cmds: Commands,
    /// Commands you moved to the background, and what MCP servers ask you (`actions.rs`, `elicitation.rs`).
    pub ops: Ops,
    /// What Claude Code's plugins show in the chat (`mods.rs`).
    pub mods: crate::mods::Mods,
    /// The files each turn changed, and Undo (`edits.rs`).
    pub edits: Edits,
    /// A hit usage limit, and waiting it out (`limit_wait.rs`).
    pub limit: crate::limit_wait::LimitWait,
    /// The rename dialog, and how the last turn ended (`titles.rs`).
    pub naming: crate::titles::Naming,
    /// How the background tasks nest, and the rows of workflow runs (`workflow.rs`).
    pub flows: crate::workflow::Flows,
    /// What the `!` commands printed that Claude hasn't read (`shell.rs`).
    pub shell: crate::shell::Shell,
    /// The `/skills` dialog (`skills.rs`).
    pub skills: crate::skills::Skills,
}

impl Session {
    /// Puts the notifications mods raised in the conversation, as notices (one that replaces a keyed one of the same mod
    /// takes its place), and returns the words to notify with.
    pub fn show_raised(&mut self) -> Vec<(String, String)> {
        let mut alerts = Vec::new();
        for raised in std::mem::take(&mut self.mods.raised) {
            let line = raised.line();
            let old = raised.replaces.and_then(|old| self.items.iter().rposition(|item| *item == Item::Notice(old.clone())));
            match old {
                Some(at) => self.items[at] = Item::Notice(line),
                None => self.items.push(Item::Notice(line)),
            }
            alerts.push((raised.head, raised.text));
        }
        alerts
    }

    /// Works `working` out: a turn is open, or a message Claude Code holds has not been finished.
    fn settle(&mut self) {
        self.working = self.turn_open || !self.lifecycle.is_empty();
        if !self.working {
            // Nothing will read what is still queued now, so it was read without an echo.
            for queued in std::mem::take(&mut self.queued) {
                self.read_queued(queued);
            }
        }
    }

    /// The Claude Code process ended: nothing runs any more.
    pub fn stopped_running(&mut self) {
        self.turn_open = false;
        self.lifecycle.clear();
        self.working = false;
        self.writing = None;
    }

    /// Starts the conversation over as the new session `id`, as `/clear`, `/new` and `/reset` do: what was said, asked and
    /// planned is gone. What Claude Code reports about itself (models, commands, mode, limits) stays.
    pub fn reset(&mut self, id: &str) {
        self.items.clear();
        self.live.clear();
        self.thinking = false;
        self.writing = None;
        self.prompts.clear();
        self.mods.cut(0);
        self.edits.clear();
        self.rewind = None;
        self.restored = None;
        self.todos.clear();
        self.creating.clear();
        self.subagents.clear();
        self.refusals.clear();
        self.blocked.clear();
        self.done.clear();
        self.rows.clear();
        self.apart.clear();
        self.agents.clear();
        self.tasks.clear();
        self.goal = None;
        self.scheduled = Default::default();
        self.suggestion = None;
        self.status = None;
        self.title = None;
        self.titled = false;
        self.stopping = false;
        self.cmds = Commands::default();
        self.id = Some(id.to_owned());
        self.cleared = true;
    }

    /// A queued message, read: into the conversation, under its uuid.
    fn read_queued(&mut self, queued: Queued) {
        self.prompts.push(Prompt { at: self.items.len(), uuid: queued.uuid.clone(), parent: None });
        let ids = self.keep_pictures(&queued.images);
        self.push_sent(&queued.uuid, sent_item(queued.text, ids), false);
    }

    /// Adds a message the chat sent, `item`, under `uuid`, and its item in the conversation; `starts` when it starts a turn.
    pub(crate) fn push_sent(&mut self, uuid: &str, item: Item, starts: bool) {
        #[cfg(any(feature = "chat", test))]
        if let Item::User(text) | Item::UserImages(text, _) = &item {
            let pictures = if let Item::UserImages(_, pictures) = &item { pictures.clone() } else { Vec::new() };
            for frame in self.frames.sent(uuid, text, pictures, starts, self.now) {
                self.conversation.frame(frame);
            }
            self.rows.insert(self.items.len(), uuid.to_owned());
        }
        #[cfg(not(any(feature = "chat", test)))]
        let _ = (uuid, starts);
        self.items.push(item);
    }

    /// The ids of pictures of yours (media type and base64), which Wings is to be given.
    fn keep_pictures(&mut self, pictures: &[(String, String)]) -> Vec<String> {
        pictures.iter().map(|(_, data)| images::keep(data)).collect()
    }

    /// Drops your message at `at` and everything after it.
    /// Says so at the top when a transcript read back came to the most entries the host gives (`chat::HISTORY_ALL`): a
    /// session longer than that has its earlier messages unread, which a conversation starting mid-way would hide.
    pub fn read_back(&mut self, entries: &[Value]) {
        if entries.len() >= HISTORY_ALL as usize {
            self.items.push(Item::Divider(EARLIER_NOT_LOADED.to_owned()));
        }
    }

    pub(crate) fn cut(&mut self, at: usize) {
        // A card that waited in what is cut goes with it.
        #[cfg(any(feature = "chat", test))]
        for item in self.items.iter().skip(at) {
            if let Item::Ask(Ask { request, answer: None, .. }) = item {
                for frame in self.frames.withdrawn(request) {
                    self.conversation.frame(frame);
                }
            }
        }
        self.items.truncate(at);
        self.named_from = self.named_from.min(at);
        self.done.retain(|of, _| *of < at);
        self.rows.retain(|of, _| *of < at);
        self.prompts.retain(|prompt| prompt.at < at);
        self.mods.cut(at);
        self.edits.cut(at);
        self.artifacts.cut(at);
    }

    /// How long the call `id` ran (ms): from its line's time to its result's, or for a command in the background, which
    /// answers at once, what its notice said when it finished.
    pub fn ran_for(&self, id: &str) -> Option<u64> {
        self.ran.get(id).copied().or_else(|| {
            self.items.iter().rev().find_map(|item| match item {
                Item::Finished(done) if done.call == id => done.took,
                _ => None,
            })
        })
    }

    /// When the call `id` was made (ms since the epoch), from its message's timestamp, while it has no result: what a running
    /// call's counting time starts from. None for a call whose message had no timestamp.
    pub fn called_at(&self, id: &str) -> Option<u64> {
        self.called.get(id).map(|at| *at as u64)
    }

    /// The calls of the turn under way, oldest first: those after your last message.
    pub fn turn_tools(&self) -> impl Iterator<Item = &Tool> {
        self.turn().iter().filter_map(|item| match item {
            Item::Tool(tool) => Some(tool),
            _ => None,
        })
    }

    /// Adds a reply or a report, done at `at`, as its transcript says, or now as it is heard live.
    fn push_done(&mut self, item: Item, at: Option<f64>) {
        let at = at.map_or(self.now, |at| at as u64);
        if at > 0 {
            self.done.insert(self.items.len(), at);
        }
        self.items.push(item);
    }

    /// When the reply or the report at `at` was done (ms since the epoch), when that is known.
    pub fn done_at(&self, at: usize) -> Option<u64> {
        self.done.get(&at).copied()
    }

    /// Adds `item` at `at`, among items already there.
    pub fn insert_item(&mut self, at: usize, item: Item) {
        self.items.insert(at, item);
        self.done = std::mem::take(&mut self.done).into_iter().map(|(of, done)| (if of >= at { of + 1 } else { of }, done)).collect();
        self.rows = std::mem::take(&mut self.rows).into_iter().map(|(of, id)| (if of >= at { of + 1 } else { of }, id)).collect();
    }

    /// Whether `text` is one of a Claude Code plugin's own slash commands (its entry in the commands list has a `plugin`
    /// key), which Claude Code holds until the turn ends, whatever the priority it was sent with.
    pub fn runs_after_turn(&self, text: &str) -> bool {
        let name = text.trim_start().strip_prefix('/').and_then(|rest| rest.split_whitespace().next());
        name.is_some_and(|name| self.commands.iter().any(|command| command.plugin && command.answers(name)))
    }

    /// The effort the model starts on in Claude Code, which the Effort row says is recommended. None until Claude Code
    /// has applied it with nothing else setting one.
    pub fn recommended_effort(&self) -> Option<String> {
        let model = self.current_model().or_else(|| self.models.iter().find(|model| model.value == "default"))?;
        self.model_defaults.iter().find(|(name, _)| *name == model.resolved).map(|(_, effort)| effort.clone())
    }

    /// The effort the menu shows as chosen: the one in use when the model lists it, else Claude Code's default for it,
    /// else High, else its first. None for a model without effort.
    pub fn shown_effort(&self) -> Option<String> {
        let model = self.current_model().or_else(|| self.models.iter().find(|model| model.value == "default"))?;
        let listed = |effort: &String| model.efforts.contains(effort);
        self.current_effort()
            .filter(listed)
            .or_else(|| self.recommended_effort().filter(listed))
            .or_else(|| model.efforts.iter().find(|effort| *effort == "high").or(model.efforts.first()).cloned())
    }

    /// The effort Claude works at: the one picked here while the model takes it, else the one Claude Code says it applies
    /// to the model, else the one your settings give the model, else theirs for all.
    pub fn current_effort(&self) -> Option<String> {
        let current = self.current_model().or_else(|| self.models.iter().find(|model| model.value == "default"));
        let model = current.map(|model| model.resolved.as_str());
        let applied = self.applied_effort.as_ref().filter(|(name, _)| Some(name.as_str()) == model).and_then(|(_, effort)| effort.clone());
        self.effort
            .clone()
            .filter(|effort| current.is_none_or(|model| model.efforts.contains(effort)))
            .or(applied)
            .or_else(|| self.model_efforts.iter().find(|(name, _)| Some(name.as_str()) == model).map(|(_, effort)| effort.clone()))
            .or_else(|| self.default_effort.clone())
    }

    /// The model the session runs on, among `models`: by its value, by the full name Claude Code reports, or by its family.
    pub fn current_model(&self) -> Option<&Model> {
        let model = self.model.as_deref()?;
        // "Default" stands for a model too, but it's the one you'd pick by its own name.
        let named = |m: &&Model| m.resolved == model && m.value != "default";
        self.models.iter().find(|m| m.value == model).or_else(|| self.models.iter().find(named)).or_else(|| self.models.iter().find(|m| m.resolved == model)).or_else(|| {
            let family = model.trim_start_matches("claude-").split('-').next()?;
            self.models.iter().find(|m| m.value == family)
        })
    }

    /// The question `request` while it waits for an answer.
    fn pending(&mut self, request: &str) -> Option<&mut Ask> {
        self.items.iter_mut().find_map(|item| match item {
            Item::Ask(ask) if ask.request == request && ask.answer.is_none() => Some(ask),
            _ => None,
        })
    }

    /// You answered the request `request`, with the option the conversation knows by `effect` or else `option`: the
    /// conversation closes it.
    pub(crate) fn answered(&mut self, request: &str, effect: Option<wings_plugin::session_provider::Effect>, option: Option<&str>) {
        #[cfg(any(feature = "chat", test))]
        {
            let known = self.conversation.requests.iter().find(|open| open.id == request).and_then(|open| open.options.iter().find(|known| Some(known.effect) == effect)).map(|known| known.id.clone());
            for frame in self.frames.answered(request, known.or(option.map(str::to_owned))) {
                self.conversation.frame(frame);
            }
        }
        #[cfg(not(any(feature = "chat", test)))]
        let _ = (request, effect, option);
    }

    /// The text of the question `request` that you can edit before allowing it. None for a tool whose card has no such field.
    pub fn proposal(&self, request: &str) -> Option<String> {
        self.items.iter().find_map(|item| match item {
            Item::Ask(ask) if ask.request == request && ask.answer.is_none() => edit_key(&ask.tool).map(|key| ask.input[key].as_str().unwrap_or_default().to_owned()),
            _ => None,
        })
    }

}

/// The kinds of `items` the view draws from the conversation (`Session::rows`), each as the conversation has it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Row {
    /// A message of yours (`User`, `UserImages`): a `user_message` the person sent.
    User,
    /// Claude's words (`Text`): an `assistant_message`.
    Reply,
    /// Pictures in Claude's reply (`Images`): an `assistant_message` with pictures and no words.
    Pictures,
    /// What Claude thought (`Thought`): a `reasoning` item.
    Thought,
    /// A subagent's hand-back (`Report`): a `subagent` item.
    Report,
}

impl Row {
    fn of(item: &Item) -> Option<Self> {
        Some(match item {
            Item::User(_) | Item::UserImages(..) => Self::User,
            Item::Text(_) => Self::Reply,
            Item::Images(_) => Self::Pictures,
            Item::Thought(..) => Self::Thought,
            Item::Report(_) => Self::Report,
            _ => return None,
        })
    }

    #[cfg(any(feature = "chat", test))]
    fn of_wire(item: &wings_plugin::session_provider::Item) -> Option<Self> {
        use wings_plugin::session_provider::ItemBody;
        Some(match &item.body {
            ItemBody::UserMessage { from: None, .. } => Self::User,
            ItemBody::AssistantMessage { text, .. } if text.is_empty() && !item.pictures.is_empty() => Self::Pictures,
            ItemBody::AssistantMessage { .. } => Self::Reply,
            ItemBody::Reasoning { .. } => Self::Thought,
            ItemBody::Subagent { .. } => Self::Report,
            _ => return None,
        })
    }
}

impl Session {
    /// The conversation's item the row at `at` of `items` is drawn from (`Row`), when it is one of them.
    #[cfg(any(feature = "chat", test))]
    pub fn row(&self, at: usize) -> Option<&wings_plugin::session_provider::Item> {
        self.conversation.item(self.rows.get(&at)?)
    }

    /// The rows the line just heard added, from `from` on, take the items its frames made, in order, by kind.
    ///
    /// A row whose item says something else than it does means the session and the frames read the line apart: one made a
    /// row the other didn't, so this row and every later one of its kind would take another's item. That kind's rows draw
    /// from the session from then on.
    fn name_rows(&mut self, from: usize) {
        if self.fresh.is_empty() {
            return;
        }
        for at in from..self.items.len() {
            let Some(kind) = Row::of(&self.items[at]).filter(|kind| !self.rows.contains_key(&at) && !self.apart.contains(kind)) else { continue };
            if let Some(next) = self.fresh.iter().position(|(made, _)| *made == kind) {
                let (_, id) = self.fresh.remove(next);
                #[cfg(any(feature = "chat", test))]
                if !self.conversation.item(&id).is_some_and(|row| agrees(&self.items[at], row)) {
                    self.apart.push(kind);
                    continue;
                }
                self.rows.insert(at, id);
            }
        }
        self.fresh.clear();
    }

    /// As if the frames of the next line made `item` too, which no row of the session is: a line the two read apart.
    #[cfg(test)]
    pub(crate) fn frames_made_more(&mut self, item: wings_plugin::session_provider::Item) {
        self.fresh.push((Row::of_wire(&item).expect("a kind of row"), item.id.clone()));
        for frame in self.frames.made(vec![wings_plugin::session_provider::Event::ItemUpdated(item)]) {
            self.conversation.frame(frame);
        }
    }

    /// Every row `line` added (from `named_from` on) that the view draws from the conversation has its item there, and every
    /// row whose item the line `updated` says the same: else the view would draw something else than the session holds. A
    /// row a test put in the session by hand has none.
    #[cfg(test)]
    pub(crate) fn check_rows(&self, line: &Value, updated: &[String]) {
        let new = self.named_from..self.items.len();
        let mut check: Vec<usize> = new.clone().filter(|at| Row::of(&self.items[*at]).is_some_and(|kind| !self.apart.contains(&kind))).collect();
        // An item this line changed that an earlier row is drawn from: rare, so the rows are looked through only then.
        if updated.iter().any(|id| !check.iter().any(|at| self.rows.get(at) == Some(id))) {
            // Within `items`: a test may empty them by hand.
            check.extend(self.rows.iter().filter(|(at, id)| **at < self.items.len() && !new.contains(at) && updated.contains(id)).map(|(at, _)| *at));
        }
        for at in check {
            let item = &self.items[at];
            let row = self.row(at);
            assert!(row.is_some_and(|row| agrees(item, row)), "row {at} is {item:?} in the session and {row:?} in the conversation after {line}");
        }
    }
}

/// Whether the conversation's `row` says what the session's `item` says: the same kind, words, pictures and hand-back.
#[cfg(any(feature = "chat", test))]
fn agrees(item: &Item, row: &wings_plugin::session_provider::Item) -> bool {
    use wings_plugin::session_provider::ItemBody;
    match (item, &row.body) {
        (Item::User(said), ItemBody::UserMessage { text, from: None, .. }) => said == text && row.pictures.is_empty(),
        (Item::UserImages(said, pictures), ItemBody::UserMessage { text, from: None, .. }) => said == text && *pictures == row.pictures,
        (Item::Text(said), ItemBody::AssistantMessage { text, .. }) => said == text,
        (Item::Images(pictures), ItemBody::AssistantMessage { text, .. }) => text.is_empty() && *pictures == row.pictures,
        (Item::Thought(said, ms), ItemBody::Reasoning { text, duration_ms, .. }) => Some(said) == text.as_ref() && *ms == duration_ms.unwrap_or(0),
        (Item::Report(report), ItemBody::Subagent { name, session, summary, note }) => {
            report.from == *session && report.name == *name && Some(&report.text) == summary.as_ref() && report.note == *note
        }
        _ => false,
    }
}

/// What Claude Code puts before text it was sent as `isSynthetic`, in the transcript, where it files the message as
/// `isMeta`: a resumed chat shows the message from what follows it.
const NOT_USER: &str = "[MESSAGE FROM NON-USER SOURCE - NOT USER INPUT]\n";

/// The `content` of a transcript entry that holds text another agent relayed, without Claude Code's marker. None for any
/// other entry.
fn unmarked(content: &Value) -> Option<Value> {
    let text = content.as_str()?.strip_prefix(NOT_USER)?;
    Some(json!(text))
}

/// A message's `content`: the text alone when there are no pictures, else a block for each picture and then the text,
/// which may be left out when there is none.
fn content(text: &str, images: &[(String, String)]) -> Value {
    if images.is_empty() {
        return json!(text);
    }
    let mut blocks: Vec<Value> = images.iter().map(|(media_type, data)| json!({ "type": "image", "source": { "type": "base64", "media_type": media_type, "data": data } })).collect();
    if !text.is_empty() {
        blocks.push(json!({ "type": "text", "text": text }));
    }
    Value::Array(blocks)
}

/// A message of yours as the conversation shows it.
fn sent_item(text: String, pictures: Vec<String>) -> Item {
    if let Some(note) = crate::actions::relayed_note(&text) {
        return Item::Notice(note);
    }
    if let Some((what, said)) = crate::blocked::allowed(&text) {
        return Item::Allowed(what, said);
    }
    if pictures.is_empty() { Item::User(text) } else { Item::UserImages(text, pictures) }
}

/// Whether the command in Claude Code's list has a `plugin` key that says which plugin it comes from.
fn is_plugin(command: &Value) -> bool {
    command["plugin"].as_str().map_or(!command["plugin"].is_null() && command["plugin"] != false, |name| !name.is_empty())
}

/// The slash commands `initialize` or a reload of the plugins lists.
pub(crate) fn commands(list: &Value) -> Vec<SlashCommand> {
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

/// A text in your name as the chat shows it: what you wrote, or a note for what Claude Code wrote in your name, which
/// starts with a tag of its own: a background task's notice, a reminder, a slash command or what it printed. The
/// caveat Claude Code puts before a command's output says nothing to you, and shows nothing.
fn said(text: &str) -> Option<Item> {
    let text = text.trim();
    let tag = text.strip_prefix('<').and_then(|rest| rest.split_once('>')).map(|(tag, _)| tag).filter(|tag| {
        tag.starts_with(|c: char| c.is_ascii_lowercase()) && tag.chars().all(|c| c.is_ascii_lowercase() || c == '-')
    });
    let Some(tag) = tag else {
        if let Some(note) = crate::actions::relayed_note(text) {
            return Some(Item::Notice(note));
        }
        if let Some((what, said)) = crate::blocked::allowed(text) {
            return Some(Item::Allowed(what, said));
        }
        return (!text.is_empty()).then(|| Item::User(text.to_owned()));
    };
    let inner = |name: &str| text.split_once(&format!("<{name}>"))?.1.split_once(&format!("</{name}>")).map(|(inside, _)| inside.trim());
    let title = match tag {
        "local-command-caveat" => return None,
        "task-notification" => match inner("summary") {
            Some(summary) => summary.to_owned(),
            None => "A background task finished".to_owned(),
        },
        "system-reminder" => "Reminder".to_owned(),
        "command-name" | "command-message" => format!("Ran {}", inner("command-name").unwrap_or("a command")),
        "local-command-stdout" => "Command output".to_owned(),
        // What a command that failed printed, as the transcript has it as one of your messages.
        "local-command-stderr" => return Some(Item::Error(format!("Command failed: {}", untagged(text)))),
        "bash-input" => format!("Ran {}", inner("bash-input").unwrap_or("a shell command")),
        "bash-stdout" | "bash-stderr" => "Shell output".to_owned(),
        // A tag of your own, like a bit of HTML you pasted.
        _ => return Some(Item::User(text.to_owned())),
    };
    Some(Item::Note(cut(&title, SUMMARY_KEPT), cut(&untagged(text), OUTPUT_KEPT)))
}

/// What a slash command that failed says, from the line Claude Code prints for it: the text goes to `stderr`, or its
/// `local_command_outcome` is `failed`. It names the command, `/boom failed: ...`, as `local_command_run` has it.
fn local_failure(line: &Value) -> Option<String> {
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

/// Who sent a prompt that isn't yours, and what it said, from the line or attachment that has it (`origin.kind` of Claude Code
/// 2.1.334: `peer` another session, `channel` an MCP server's channel, `task-notification` with the subkind
/// `scheduled-trigger` a scheduled task's stored prompt, which also carries `scheduledTaskId`). None for yours, for a
/// background task's own notice, and for the kinds other parts read (a hand-back, the coordinator's messages).
fn sent_by(line: &Value, content: &Value) -> Option<(String, String)> {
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

/// What a background task is, as the line where it ended names it.
fn task_kind(kind: &str) -> &'static str {
    match kind {
        "local_agent" => "Agent",
        "local_bash" => "Command",
        _ if kind.starts_with("monitor") => "Monitor",
        _ => "Task",
    }
}

/// `said`, but a background task's notices, which a transcript has as one of your messages, each become the line where the
/// task ended. A notice with no status, like a monitor's event, stays a note.
fn said_or_finished(text: &str) -> Vec<Item> {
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
            Some(Item::Finished(Finished {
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
fn untagged(text: &str) -> String {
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

/// A call's result without the `<tool_use_error>` tags Claude Code wraps a refused call's error in.
fn unwrapped(output: &str) -> &str {
    let trimmed = output.trim();
    trimmed.strip_prefix("<tool_use_error>").and_then(|rest| rest.strip_suffix("</tool_use_error>")).map_or(output, str::trim)
}

/// The field a tool's summary is made from, as (name, text): the command it runs, the file or the pattern, or else its
/// first text input.
fn summarized<'a>(tool: &str, input: &'a Value) -> Option<(&'a str, &'a str)> {
    let key = match tool {
        "Bash" => "command",
        "Read" | "Edit" | "Write" | "NotebookEdit" => "file_path",
        "Grep" | "Glob" => "pattern",
        "WebFetch" => "url",
        "WebSearch" => "query",
        "Task" | "Agent" => "description",
        _ => "",
    };
    let fields = input.as_object()?;
    let text = |(name, value): (&'a String, &'a Value)| Some((name.as_str(), value.as_str()?));
    fields.get_key_value(key).and_then(text).or_else(|| fields.iter().find_map(text))
}

/// A tool call's input whole, as `Input` keeps it, each part cut at the most a tool's output keeps.
fn input_of(tool: &str, input: &Value) -> Input {
    let summarized = summarized(tool, input);
    let whole = summarized.map(|(_, text)| text.trim()).filter(|text| *text != summary(tool, input)).map(|text| cut(text, OUTPUT_KEPT)).unwrap_or_default();
    let shown = matches!(tool, "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Read" | "TodoWrite" | "TaskCreate" | "TaskUpdate");
    let fields = input.as_object().filter(|_| !shown).into_iter().flatten().filter(|(name, _)| Some(name.as_str()) != summarized.map(|(name, _)| name));
    let fields = fields.map(|(name, value)| (name.clone(), cut(&value.as_str().map_or_else(|| value.to_string(), str::to_owned), OUTPUT_KEPT))).collect();
    Input { whole, fields }
}

/// What a tool is doing, in one line: the command it runs, the file or the pattern, or else its first text input.
pub fn summary(tool: &str, input: &Value) -> String {
    if let Some(said) = crate::scheduled::summary(tool, input) {
        return said;
    }
    let text = summarized(tool, input).map(|(_, text)| text).unwrap_or_default();
    // A command's indented script or aligned text, said on one line, would show its runs of spaces as gaps.
    let line: Vec<&str> = text.lines().next().unwrap_or_default().split_whitespace().collect();
    cut(&line.join(" "), SUMMARY_KEPT)
}

impl Session {
    /// Shows `used` percent of the limit `label`, the 5-hour one first.
    fn set_limit(&mut self, label: &'static str, used: f64, resets: Option<f64>) {
        self.limits.retain(|(shown, ..)| *shown != label);
        self.limits.push((label, used.round() as u64, resets));
        self.limits.sort_by_key(|(shown, ..)| *shown != "5h");
    }

    /// Notes a Skill call whose result says an MCP server served the skill: `tool_use_result` as Claude Code prints it,
    /// `toolUseResult` in a transcript.
    fn served_skill(&mut self, content: &Value, result: &Value) {
        if result["fromMcpServer"] != true {
            return;
        }
        let ids = content.as_array().into_iter().flatten().filter_map(|block| block["tool_use_id"].as_str());
        let skills: Vec<String> = ids.filter(|id| self.items.iter().any(|item| matches!(item, Item::Tool(tool) if tool.id == *id && tool.name == "Skill"))).map(str::to_owned).collect();
        self.mcp_skills.extend(skills);
    }

    /// Whether `tool` still runs: it has no result and was not cut off by the death of a Claude Code process.
    pub fn runs(&self, tool: &Tool) -> bool {
        tool.output.is_none() && !self.interrupted.contains(&tool.id)
    }

    /// Whether `tool` was cut off: it has no result, and the Claude Code process that ran it ended before it answered.
    pub fn was_interrupted(&self, tool: &Tool) -> bool {
        tool.output.is_none() && self.interrupted.contains(&tool.id)
    }

    /// Called once the transcript of a resumed session is read, before the new Claude Code process says anything: a call
    /// the transcript holds without a result belonged to a process that is gone, since a process that ends writes none
    /// and Claude Code does not rerun it on resume (measured in real transcripts). Nothing here depends on timing: only on
    /// which process the call was heard from. A call this process makes is never in the set.
    pub fn stop_replayed(&mut self) {
        let cut: Vec<String> = self.items.iter().filter_map(|item| match item {
            Item::Tool(tool) if tool.output.is_none() => Some(tool.id.clone()),
            _ => None,
        }).collect();
        self.interrupted.extend(cut);
    }

    /// What Claude is doing now, as the line under the conversation says it: the tool it runs, else thinking or writing.
    pub fn activity(&self) -> String {
        if let Some(status) = &self.status {
            return status.clone();
        }
        if let Some(writing) = &self.writing {
            return writing.label();
        }
        let running = self.items.iter().rev().find_map(|item| match item {
            Item::Tool(tool) if self.runs(tool) => Some(tool),
            _ => None,
        });
        match running {
            _ if self.thinking => "Thinking".into(),
            Some(tool) => doing(&tool.name, &tool.summary),
            None if !self.live.is_empty() => "Writing".into(),
            None => "Working".into(),
        }
    }

    /// The items of the turn under way: those after your last message.
    fn turn(&self) -> &[Item] {
        let start = self.items.iter().rposition(|item| matches!(item, Item::User(_) | Item::UserImages(..))).map_or(0, |at| at + 1);
        &self.items[start..]
    }

    /// The subagents the turn under way started: how many, and how many of them still run.
    pub fn turn_subagents(&self) -> (usize, usize) {
        self.turn().iter().fold((0, 0), |(started, running), item| match item {
            Item::Tool(tool) if matches!(tool.name.as_str(), "Task" | "Agent") => (started + 1, running + usize::from(self.runs(tool))),
            _ => (started, running),
        })
    }

    /// How many subagents the turn waits on, when it waits on nothing else: every call still running is a subagent's, and
    /// Claude neither thinks nor writes. None otherwise.
    pub fn waiting_on_subagents(&self) -> Option<usize> {
        if self.thinking || !self.live.is_empty() {
            return None;
        }
        let running: Vec<&Tool> = self.turn().iter().filter_map(|item| match item {
            Item::Tool(tool) if self.runs(tool) => Some(tool),
            _ => None,
        }).collect();
        (!running.is_empty() && running.iter().all(|tool| matches!(tool.name.as_str(), "Task" | "Agent"))).then_some(running.len())
    }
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

/// A running tool call in a few words, as Claude Code's own status line puts it: "Running pnpm test", "Calling wings".
fn doing(tool: &str, summary: &str) -> String {
    let file = summary.rsplit('/').next().unwrap_or(summary);
    match tool {
        "Bash" => format!("Running {}", cut(summary, 60)),
        "Read" => format!("Reading {file}"),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Editing {file}"),
        "Write" => format!("Writing {file}"),
        "Grep" | "Glob" => format!("Searching for {}", cut(summary, 60)),
        "WebSearch" => "Searching the web".into(),
        "WebFetch" => format!("Fetching {}", cut(summary, 60)),
        "Task" | "Agent" => "Running a subagent".into(),
        crate::shared_files::TOOL => "Sharing files".into(),
        UNNAMED => "Using a tool with no name".into(),
        // MCP tools are mcp__<server>__<tool>, and a plugin's server is plugin_<plugin>_<server>.
        _ => match tool.strip_prefix("mcp__").and_then(|rest| rest.split("__").next()) {
            Some(server) => format!("Calling {}", if server.starts_with("plugin_") { server.rsplit('_').next().unwrap_or(server) } else { server }),
            None => format!("Using {tool}"),
        },
    }
}

/// What a tool is asked to do, as a permission card shows it: the whole command, the change an edit makes, the file a
/// write leaves, else the input as Claude sent it. Whatever else the input holds follows as JSON, so nothing that runs is
/// left off the card.
fn ask_detail(tool: &str, input: &Value) -> String {
    ask_text(tool, input, true)
}

/// `ask_detail` without the lines of an edit or a write: its path, and what else the input holds. A card that draws the change
/// as a diff shows this above it.
pub(crate) fn ask_head(tool: &str, input: &Value) -> String {
    ask_text(tool, input, false)
}

fn ask_text(tool: &str, input: &Value, whole: bool) -> String {
    let field = |key: &str| shown(input[key].as_str().unwrap_or_default(), true);
    let change = |edit: &Value| {
        let lines = |key: &str, mark: &str| edit[key].as_str().unwrap_or_default().lines().map(|line| format!("{mark} {}", shown(line, true))).collect::<Vec<_>>();
        let every = if edit["replace_all"] == true { "Every match of:\n" } else { "" };
        format!("{every}{}\n{}", lines("old_string", "−").join("\n"), lines("new_string", "+").join("\n"))
    };
    let (said, keys): (String, &[&str]) = match tool {
        // A command's description is Claude's words about it, which don't run.
        "Bash" => (shown(input["command"].as_str().unwrap_or_default().trim(), false), &["command", "description"]),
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
pub(crate) fn shown(text: &str, one_line: bool) -> String {
    let plain = |c: char| {
        matches!(c, ' '..='~')
            || (!one_line && matches!(c, '\n' | '\t'))
            // Hangul fillers are letters that draw nothing.
            || (!c.is_ascii() && c.is_alphanumeric() && !matches!(c, '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}'))
    };
    text.chars().map(|c| if plain(c) { c.to_string() } else { format!("\\u{{{:x}}}", c as u32) }).collect()
}

/// Why Claude Code asks, in one line: its title, description and reason, without what two of them say alike.
fn reason(request: &Value) -> Option<String> {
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
fn caution(request: &Value) -> bool {
    request["decision_reason_type"] == "safetyCheck" || request["classifier_approvable"] == false
}

/// `text` as one line of plain words: Claude Code's reasons can carry terminal colour codes.
fn unescaped(text: &str) -> String {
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

fn progress(status: &str) -> Progress {
    match status {
        "in_progress" => Progress::Active,
        "completed" => Progress::Done,
        _ => Progress::Pending,
    }
}

/// What a tool call's input holds beyond its summary: the diff of an edit, the start of a file written, a whole
/// command.
fn detail(tool: &str, input: &Value) -> Detail {
    match tool {
        "Edit" | "MultiEdit" => {
            let one = [input.clone()];
            let edits = if tool == "MultiEdit" { input["edits"].as_array().map_or(&[][..], Vec::as_slice) } else { &one[..] };
            let mut diff = Diff::default();
            let mut total = 0;
            for edit in edits {
                let (old, new) = (edit["old_string"].as_str().unwrap_or_default(), edit["new_string"].as_str().unwrap_or_default());
                for (added, lines) in [(false, old), (true, new)] {
                    for line in lines.lines() {
                        total += 1;
                        match added {
                            true => diff.added += 1,
                            false => diff.removed += 1,
                        }
                        if diff.lines.len() < DIFF_KEPT {
                            diff.lines.push((added, cut(line, SUMMARY_KEPT)));
                        }
                    }
                }
            }
            diff.more = total - diff.lines.len();
            Detail::Diff(diff)
        }
        "Write" => {
            let content = input["content"].as_str().unwrap_or_default();
            Detail::Write { lines: content.lines().count(), head: content.lines().take(WRITE_KEPT).map(|line| cut(line, SUMMARY_KEPT)).collect() }
        }
        "Bash" => Detail::Command(cut(input["command"].as_str().unwrap_or_default(), OUTPUT_KEPT)),
        "Read" => {
            let (offset, limit) = (input["offset"].as_u64(), input["limit"].as_u64());
            Detail::Read(match (offset, limit) {
                (start, Some(limit)) if limit > 0 => Some(format!("lines {}–{}", start.unwrap_or(1), start.unwrap_or(1) + limit - 1)),
                (Some(start), None) => Some(format!("from line {start}")),
                _ => None,
            })
        }
        "Grep" | "Glob" => Detail::Search,
        name if BROWSE_TOOLS.contains(&name) => Detail::Browsed(input["url"].as_str().unwrap_or_default().to_owned()),
        crate::findings::TOOL => Detail::Findings(crate::findings::Findings::parse(input)),
        crate::shared_files::TOOL => {
            let shared = crate::shared_files::Shared::parse(input);
            for file in shared.files.iter().filter(|file| crate::shared_files::is_picture(file)) {
                crate::images::keep_file(file);
            }
            Detail::Shared(shared)
        }
        _ => Detail::Plain,
    }
}

/// The first `cap` lines of an output, and how many lines are left out after them.
pub fn first_lines(output: &str, cap: usize) -> (&str, usize) {
    match output.match_indices('\n').nth(cap.saturating_sub(1)) {
        Some((end, _)) => (&output[..end], output[end + 1..].lines().count()),
        None => (output, 0),
    }
}

/// The exit code Claude Code puts first in a failed command's output: "Exit code 1".
pub fn exit_code(output: &str) -> Option<i32> {
    output.strip_prefix("Exit code ")?.split_whitespace().next()?.parse().ok()
}

/// How many files a Grep or Glob found, as what it printed says: "Found 12 files" and one path a line. A Grep that
/// printed matching lines has no count.
pub fn files_found(tool: &str, output: &str) -> Option<usize> {
    let first = output.lines().next().unwrap_or_default();
    if first.starts_with("No ") && first.ends_with(" found") {
        return Some(0);
    }
    match first.strip_prefix("Found ") {
        Some(rest) => rest.split_whitespace().next()?.parse().ok(),
        None if tool == "Glob" => Some(output.lines().filter(|line| !line.trim().is_empty()).count()),
        None => None,
    }
}

/// The `text` of each `{ type: "text", text }` part.
fn texts(parts: &[Value]) -> Vec<String> {
    parts.iter().filter_map(|part| part["text"].as_str().or(part.as_str()).map(str::to_owned)).collect()
}

/// At most `max` bytes of `text`, cut at a character, with `…` where it was cut.
pub(crate) fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let end = (0..=max).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    format!("{}…", &text[..end])
}

mod claude_in;
mod claude_out;
mod command;
mod event;
mod frames;
mod heard;

pub(crate) use claude_out::{answer, ask, cancel, encode, shell, ui};
pub(crate) use command::{Command, Flag, Mcp, Request, Ui};
use claude_out::uuid;
#[cfg(test)]
pub(crate) use claude_in::progress_of;
use event::{Event, LiveTask, Permission, Revert, Window};
pub(crate) use heard::Heard;

#[cfg(test)]
mod golden_tests;
#[cfg(test)]
mod parity_tests;
#[cfg(test)]
mod tests;

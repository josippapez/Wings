//! A tool call as a row: its one-line summary, what its input holds beyond it, what it says while it is being written.

use super::*;

/// A tool call whose input is still streaming in: the tool, and as much of its path as the partial JSON has said.
#[derive(Debug, Default, PartialEq)]
pub struct Writing {
    pub tool: String,
    /// The input read so far, until the path is found or `WRITING_KEPT`.
    pub(super) json: String,
    pub path: Option<String>,
}

/// How much of a streaming input is searched for the path: it comes first in the tools that name one.
const WRITING_KEPT: usize = 2_000;

impl Writing {
    /// Takes in the next piece of the input's JSON. Nothing is kept once the path is known or the cap is hit, so a large
    /// write costs no more than a small one.
    pub(super) fn push(&mut self, piece: &str) {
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
    pub(super) fn json_len(&self) -> usize {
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
            tool if is_subagent_tool(tool) => "Writing a task for a subagent".into(),
            tool => doing(tool, ""),
        }
    }
}

/// The field a tool's summary is made from, as (name, text): the command it runs, the file or the pattern, or else its
/// first text input.
pub(super) fn summarized<'a>(tool: &str, input: &'a Value) -> Option<(&'a str, &'a str)> {
    let key = match tool {
        "Bash" => "command",
        "Read" | "Edit" | "Write" | "NotebookEdit" => "file_path",
        "Grep" | "Glob" => "pattern",
        "WebFetch" => "url",
        "WebSearch" => "query",
        tool if is_subagent_tool(tool) => "description",
        _ => "",
    };
    let fields = input.as_object()?;
    let text = |(name, value): (&'a String, &'a Value)| Some((name.as_str(), value.as_str()?));
    fields.get_key_value(key).and_then(text).or_else(|| fields.iter().find_map(text))
}

/// A tool call's input whole, as `Input` keeps it, each part cut at the most a tool's output keeps.
pub(super) fn input_of(tool: &str, input: &Value) -> Input {
    let summarized = summarized(tool, input);
    let whole = summarized.map(|(_, text)| text.trim()).filter(|text| *text != summary(tool, input)).map(|text| cut(text, OUTPUT_KEPT)).unwrap_or_default();
    let shown = matches!(tool, "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Read" | "TodoWrite" | "TaskCreate" | "TaskUpdate");
    let fields = input.as_object().filter(|_| !shown).into_iter().flatten().filter(|(name, _)| Some(name.as_str()) != summarized.map(|(name, _)| name));
    let fields = fields.map(|(name, value)| (name.clone(), cut(&value.as_str().map_or_else(|| value.to_string(), str::to_owned), OUTPUT_KEPT))).collect();
    Input { whole, fields }
}

/// Whether `name` is the tool that starts a subagent: Claude Code names it Task or Agent, by version.
pub fn is_subagent_tool(name: &str) -> bool {
    matches!(name, "Task" | "Agent")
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

/// A running tool call in a few words, as Claude Code's own status line puts it: "Running pnpm test", "Calling wings".
pub(crate) fn doing(tool: &str, summary: &str) -> String {
    let file = summary.rsplit('/').next().unwrap_or(summary);
    match tool {
        "Bash" => format!("Running {}", cut(summary, 60)),
        "Read" => format!("Reading {file}"),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Editing {file}"),
        "Write" => format!("Writing {file}"),
        "Grep" | "Glob" => format!("Searching for {}", cut(summary, 60)),
        "WebSearch" => "Searching the web".into(),
        "WebFetch" => format!("Fetching {}", cut(summary, 60)),
        tool if is_subagent_tool(tool) => "Running a subagent".into(),
        crate::shared_files::TOOL => "Sharing files".into(),
        UNNAMED => "Using a tool with no name".into(),
        // MCP tools are mcp__<server>__<tool>, and a plugin's server is plugin_<plugin>_<server>.
        _ => match tool.strip_prefix("mcp__").and_then(|rest| rest.split("__").next()) {
            Some(server) => format!("Calling {}", if server.starts_with("plugin_") { server.rsplit('_').next().unwrap_or(server) } else { server }),
            None => format!("Using {tool}"),
        },
    }
}

/// What a tool call's input holds beyond its summary: the diff of an edit, the start of a file written, a whole
/// command.
pub(super) fn detail(tool: &str, input: &Value) -> Detail {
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

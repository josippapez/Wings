//! A tool call as a line: the field its summary is made from, its one-line summary, and which tool starts a subagent.

use serde_json::Value;

use crate::{SUMMARY_KEPT, cut};

/// Whether `command` runs or copies something on another of your computers (`wings run`, `wings copy`), whatever is in front
/// of it. Quotes don't matter, so it is also found in a command given to another shell.
pub fn runs_elsewhere(command: &str) -> bool {
    let plain = command.replace(['\'', '"'], "").to_ascii_lowercase();
    // A backslash is part of a path on Windows and nothing in Bash.
    [plain.replace('\\', ""), plain.replace('\\', "/")].iter().any(|line| {
        let there = |words: &[&str]| words.windows(2).any(|pair| program(pair[0]) == "wings" && matches!(pair[1], "run" | "copy"));
        // Both ways: a quoted `>` is no redirection, and what follows `<` may be a command.
        there(&line.split(|c| between(c) || matches!(c, '<' | '>')).filter(|word| !word.is_empty()).collect::<Vec<_>>()) || there(&unredirected(line))
    })
}

fn between(c: char) -> bool {
    c.is_whitespace() || ";&|(){}`".contains(c)
}

/// The words of `line` without its redirections, which may stand between any two.
fn unredirected(line: &str) -> Vec<&str> {
    let (mut words, mut target) = (Vec::new(), false);
    for word in line.split(between).filter(|word| !word.is_empty()) {
        if std::mem::take(&mut target) {
            continue;
        }
        let (before, after) = word.split_once(['<', '>']).map_or((word, None), |(before, after)| (before, Some(after)));
        if after.is_none() || !before.bytes().all(|b| b.is_ascii_digit()) {
            words.push(before);
        }
        target = after.is_some_and(|after| after.trim_start_matches(['<', '>']).is_empty());
    }
    words
}

/// The program `word` starts, in lower case and without its folder: `Wings` and `/opt/wings.exe` start `wings`.
pub fn program(word: &str) -> String {
    let name = word.rsplit('/').next().unwrap_or(word).to_ascii_lowercase();
    [".exe", ".cmd", ".bat"].iter().find_map(|end| name.strip_suffix(end)).unwrap_or(&name).to_owned()
}

/// Whether `name` is a tool that runs a shell command: Bash, and on Windows the PowerShell tool, which takes the same
/// input (`command`, `description`, `timeout`, `run_in_background`).
pub fn is_shell(name: &str) -> bool {
    matches!(name, "Bash" | "PowerShell")
}

/// The field a tool's summary is made from, as (name, text): the command it runs, the file or the pattern, or else its
/// first text input.
pub fn summarized<'a>(tool: &str, input: &'a Value) -> Option<(&'a str, &'a str)> {
    let key = match tool {
        tool if is_shell(tool) => "command",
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

/// Whether `name` is the tool that starts a subagent: Claude Code names it Task or Agent, by version.
pub fn is_subagent_tool(name: &str) -> bool {
    matches!(name, "Task" | "Agent")
}

/// What a tool is doing, in one line: the command it runs, the file or the pattern, or else its first text input.
pub fn summary(tool: &str, input: &Value) -> String {
    if let Some(said) = scheduled::summary(tool, input) {
        return said;
    }
    let text = summarized(tool, input).map(|(_, text)| text).unwrap_or_default();
    // A command's indented script or aligned text, said on one line, would show its runs of spaces as gaps.
    let line: Vec<&str> = text.lines().next().unwrap_or_default().split_whitespace().collect();
    cut(&line.join(" "), SUMMARY_KEPT)
}

/// What the scheduling tools do, in one line.
pub mod scheduled {
    use serde_json::Value;
    use wings_plugin::format::truncate;


    /// What a tool call does, in one line, for the four tools; None for any other.
    pub fn summary(tool: &str, input: &Value) -> Option<String> {
        let text = |key: &str| input[key].as_str().map(|said| said.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|said| !said.is_empty());
        Some(truncate(
            &match tool {
                "CronCreate" => line(&text("prompt")?, text("cron").as_deref().unwrap_or_default(), input["recurring"] != false),
                "CronList" => "List the scheduled tasks".to_owned(),
                "CronDelete" => format!("Cancel scheduled task {}", text("id")?),
                "ScheduleWakeup" if input["stop"] == true => "Stop the loop's pending wakeup".to_owned(),
                "ScheduleWakeup" => {
                    let after = format!("Wake up in {}", span(input["delaySeconds"].as_u64()?));
                    match text("reason") {
                        Some(reason) => format!("{after} · {reason}"),
                        None => after,
                    }
                }
                _ => return None,
            },
            160,
        ))
    }

    /// "say hi · Every 10 minutes · recurring".
    pub fn line(what: &str, when: &str, recurring: bool) -> String {
        let when = if when.is_empty() { String::new() } else { format!(" · {when}") };
        format!("{what}{when} · {}", if recurring { "recurring" } else { "once" })
    }

    /// "30 s", "5 min", "1 h 30 min".
    pub fn span(seconds: u64) -> String {
        match seconds {
            0..60 => format!("{seconds} s"),
            60..3600 => format!("{} min", seconds.div_ceil(60)),
            _ => match seconds % 3600 / 60 {
                0 => format!("{} h", seconds / 3600),
                minutes => format!("{} h {minutes} min", seconds / 3600),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_powershell_tool_reads_as_bash_does() {
        let input = json!({ "command": "Get-ChildItem -Recurse", "description": "List files" });
        assert_eq!(super::summary("PowerShell", &input), "Get-ChildItem -Recurse");
        assert_eq!(crate::frames::ask_title("PowerShell", &input), "Claude wants to run a command");
        assert_eq!(crate::ask::ask_detail("PowerShell", &input), crate::ask::ask_detail("Bash", &input));
        assert_eq!(crate::ask::edit_key("PowerShell"), Some("command"));
        assert_eq!(crate::frames::action("PowerShell"), wings_plugin::session_provider::ToolAction::Run);
    }
}

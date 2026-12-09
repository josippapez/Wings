//! A tool call as a line: the field its summary is made from, its one-line summary, and which tool starts a subagent.

use serde_json::Value;

use crate::{SUMMARY_KEPT, cut};

/// The field a tool's summary is made from, as (name, text): the command it runs, the file or the pattern, or else its
/// first text input.
pub fn summarized<'a>(tool: &str, input: &'a Value) -> Option<(&'a str, &'a str)> {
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

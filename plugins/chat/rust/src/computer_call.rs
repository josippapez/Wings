//! A command Claude ran on another of your computers: `wings run <computer> '<command>'` in Bash. The chat shows the command
//! itself with the computer's name beside it, as it would one that ran here.

use crate::{
    session::{Detail, Tool, is_shell},
    shell_cmd,
};

#[derive(Clone, Debug, PartialEq)]
pub struct There {
    pub computer: String,
    pub command: String,
}

/// None when the line does anything more, here or there: the chat then shows it whole, so nothing it does stays out of sight.
pub fn of_command(command: &str) -> Option<There> {
    let command = command.trim();
    if !command.starts_with("wings run ") {
        return None;
    }
    let (line, script) = match command.split_once('\n').and_then(|(line, rest)| script(line, rest)) {
        Some((line, script)) => (line, Some(script)),
        None => (command, None),
    };
    if acts_here(line) {
        return None;
    }
    let words = shell_cmd::single(line)?;
    let [_, _, computer, rest @ ..] = words.as_slice() else { return None };
    let rest = if let [flag, _, rest @ ..] = rest && flag == "--in" { rest } else { rest };
    let rest = rest.strip_prefix(&["--".to_owned()]).unwrap_or(rest);
    let command = match (rest, script) {
        ([dash], Some(script)) if dash == "-" => script.trim().to_owned(),
        ([], _) | (_, Some(_)) => return None,
        (rest, None) => rest.join(" "),
    };
    (!computer.starts_with('-')).then(|| There { computer: computer.clone(), command })
}

/// A script given on standard input, `wings run gaming-pc - <<'EOF'` and its lines: the line before it and the script. The
/// name that ends it is in quotes, or this computer's shell would fill the script in, and nothing comes after it.
fn script<'a>(line: &'a str, rest: &'a str) -> Option<(&'a str, &'a str)> {
    let (line, name) = line.trim_end().split_once(" <<")?;
    let name = ['\'', '"'].iter().find_map(|quote| name.strip_prefix(*quote)?.strip_suffix(*quote))?;
    let (script, last) = rest.rsplit_once('\n')?;
    (last == name && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && script.lines().all(|line| line != name)).then_some((line, script))
}

/// Whether this computer's shell does something of its own with `line`: runs a command inside it, or reads or writes a file.
/// Text in single quotes is only text.
fn acts_here(line: &str) -> bool {
    let (mut quote, mut chars) = (None, line.char_indices());
    while let Some((at, ch)) = chars.next() {
        let after = &line[at + ch.len_utf8()..];
        match (quote, ch) {
            (Some('\''), _) if ch != '\'' => {}
            (Some(open), _) if ch == open => quote = None,
            (_, '`') => return true,
            (_, '$') if after.starts_with(['(', '\'']) => return true,
            (_, '\\') => _ = chars.next(),
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(ch),
            (None, '<' | '(') => return true,
            // `2>&1` and `2>/dev/null` write no file.
            (None, '>') if !["&1", "/dev/null"].contains(&after.split([' ', '|']).next().unwrap_or_default()) => return true,
            _ => {}
        }
    }
    false
}

pub fn of_tool(tool: &Tool) -> Option<There> {
    match &tool.detail {
        Detail::Command(command) if is_shell(&tool.name) => of_command(command),
        _ => None,
    }
}

/// " on gaming-pc" when every command in `tools` ran there, or " (2 on gaming-pc)" when only some did.
pub fn where_ran(tools: &[&Tool]) -> String {
    let commands: Vec<Option<There>> = tools.iter().filter(|tool| is_shell(&tool.name)).map(|tool| of_tool(tool)).collect();
    let mut computers: Vec<String> = commands.iter().flatten().map(|there| there.computer.clone()).collect();
    computers.sort();
    computers.dedup();
    let there = commands.iter().flatten().count();
    match computers.as_slice() {
        [] => String::new(),
        computers if there == commands.len() => format!(" on {}", computers.join(" and ")),
        computers => format!(" ({there} on {})", computers.join(" and ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(command: &str) -> Option<(String, String)> {
        of_command(command).map(|there| (there.computer, there.command))
    }

    #[test]
    fn the_command_and_the_computer_are_read_out_of_wings_run() {
        let is = |computer: &str, command: &str| Some((computer.to_owned(), command.to_owned()));
        assert_eq!(there("wings run gaming-pc 'Get-Content train.log -Tail 3'"), is("gaming-pc", "Get-Content train.log -Tail 3"));
        assert_eq!(there("wings run gaming-pc --in 'C:\\Projects' 'git status' | tail -5"), is("gaming-pc", "git status"));
        assert_eq!(there("wings run gaming-pc - <<'EOF'\ncd app\nnpm test\nEOF"), is("gaming-pc", "cd app\nnpm test"));
        assert_eq!(there("wings run gaming-pc \"echo it's $(id)\""), None);
        assert_eq!(there("wings run gaming-pc '$(Get-Date) > a.txt' 2>&1 | tail -5"), is("gaming-pc", "$(Get-Date) > a.txt"));
        for here in ["wings run", "wings run gaming-pc", "wings running", "echo 'wings run gaming-pc x'", "wings run gaming-pc a && rm b"] {
            assert_eq!(there(here), None, "{here}");
        }
    }

    /// What this computer runs too is never shown as only a command there.
    #[test]
    fn a_line_that_also_does_something_here_is_shown_whole() {
        for here in [
            "wings run gaming-pc - <<'EOF'\ndir\nEOF\nrm -rf notes",
            "wings run gaming-pc - <<'EOF'\ndir\nEOF\nrm -rf notes\nEOF",
            "wings run gaming-pc - <<'EOF'; rm -rf notes\ndir\nEOF",
            "wings run gaming-pc - <<EOF\n$(rm -rf notes)\nEOF",
            "wings run gaming-pc 'dir' <<'EOF'\nx\nEOF",
            "wings run gaming-pc \"$(rm -rf notes)\"",
            "wings run gaming-pc `rm -rf notes`",
            "wings run gaming-pc $'\\'' ; rm -rf notes ; ''",
            "wings run gaming-pc 'type a.txt' > notes",
            "wings run gaming-pc 'type a.txt' 2>/dev/nullx",
            "wings run gaming-pc - < notes",
            "PATH=/tmp wings run gaming-pc dir",
        ] {
            assert_eq!(there(here), None, "{here}");
        }
    }

    #[test]
    fn a_run_says_where_its_commands_ran() {
        let tool = |command: &str| Tool { id: "t".into(), name: "Bash".into(), summary: String::new(), output: None, detail: Detail::Command(command.into()), input: Default::default(), images: Vec::new() };
        let (pc, mac) = (tool("wings run gaming-pc 'dir'"), tool("ls"));
        assert_eq!(where_ran(&[&pc, &pc]), " on gaming-pc");
        assert_eq!(where_ran(&[&pc, &mac]), " (1 on gaming-pc)");
        assert_eq!(where_ran(&[&mac]), "");
    }
}

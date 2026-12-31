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

pub fn of_command(command: &str) -> Option<There> {
    if !command.contains("wings run ") {
        return None;
    }
    // A script given on standard input: its lines are the command.
    let (line, script) = match command.split_once("<<") {
        Some((line, script)) => (line, script.split_once('\n').map(|(_, script)| script.rsplit_once('\n').map_or("", |(script, _)| script))),
        None => (command, None),
    };
    let words = shell_cmd::single(line.trim())?;
    let [wings, run, computer, rest @ ..] = words.as_slice() else { return None };
    if wings != "wings" || run != "run" || computer.starts_with('-') {
        return None;
    }
    let rest = if let [flag, _, rest @ ..] = rest && flag == "--in" { rest } else { rest };
    let command = match (rest, script) {
        ([dash], Some(script)) if dash == "-" => script.trim().to_owned(),
        ([], _) => return None,
        (rest, _) => rest.join(" "),
    };
    Some(There { computer: computer.clone(), command })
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
        for here in ["wings run", "wings run gaming-pc", "wings running", "echo 'wings run gaming-pc x'", "wings run gaming-pc a && rm b"] {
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

//! A command Claude ran on another of your computers: `wings run <computer> '<command>'` in Bash. The chat shows the command
//! itself with the computer's name beside it, as it would one that ran here. So this reads only lines it is sure of: on any
//! other the shell here might do something the chat then wouldn't show.

use crate::session::{Detail, Tool, is_shell};

#[derive(Clone, Debug, PartialEq)]
pub struct There {
    pub computer: String,
    /// The folder it was told to begin in.
    pub folder: Option<String>,
    pub command: String,
}

const BLANK: [char; 2] = [' ', '\t'];

/// None when the line does anything more, here or there: the chat then shows it whole.
fn of_command(command: &str) -> Option<There> {
    let command = command.trim_start_matches([' ', '\t', '\n']).trim_end_matches('\n');
    let (line, script) = match script(command) {
        Some((line, script)) => (line, Some(script)),
        None => (command, None),
    };
    let words = words(line)?;
    let [wings, run, computer, rest @ ..] = words.as_slice() else { return None };
    if wings != "wings" || run != "run" || computer.starts_with('-') {
        return None;
    }
    let (folder, rest) = if let [flag, folder, rest @ ..] = rest && flag == "--in" { (Some(folder.clone()), rest) } else { (None, rest) };
    let rest = rest.strip_prefix(&["--".to_owned()]).unwrap_or(rest);
    let command = match (rest, script) {
        ([dash], Some(script)) if dash == "-" => script.trim().to_owned(),
        ([], _) | (_, Some(_)) => return None,
        (rest, None) => rest.join(" "),
    };
    Some(There { computer: computer.clone(), folder, command })
}

/// A script given on standard input, `wings run gaming-pc - <<'EOF'` and its lines: the line before it and the script. The
/// name that ends it is in quotes, or this computer's shell would fill the script in, and nothing comes after it.
fn script(command: &str) -> Option<(&str, &str)> {
    let (line, rest) = command.split_once('\n')?;
    let (line, name) = line.trim_end_matches(BLANK).split_once(" <<")?;
    let name = ['\'', '"'].iter().find_map(|quote| name.strip_prefix(*quote)?.strip_suffix(*quote))?;
    let (script, last) = rest.rsplit_once('\n')?;
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    // After a pipe the script is the next program's.
    (plain && last == name && !line.contains('|') && script.lines().all(|line| line != name)).then_some((line, script))
}

/// The words of `line` when it is one program with plain words, as both bash and zsh read it. An output thrown away and a
/// `| head` or `| tail` after it change nothing.
fn words(line: &str) -> Option<Vec<String>> {
    let (mut words, mut rest) = (Vec::new(), line);
    loop {
        rest = rest.trim_start_matches(BLANK);
        if rest.is_empty() {
            return Some(words);
        }
        if let Some(piped) = rest.strip_prefix('|') {
            return only_cuts(piped).then_some(words);
        }
        let redirected = ["2>&1", "2>/dev/null"].iter().find_map(|to| rest.strip_prefix(to)).filter(|after| after.is_empty() || after.starts_with([' ', '\t', '|']));
        if let Some(after) = redirected {
            rest = after;
            continue;
        }
        let (word, after) = word(rest)?;
        words.push(word);
        rest = after;
    }
}

/// The word `text` begins with and what follows it. None for anything a shell does more with than take it as it is.
fn word(text: &str) -> Option<(String, &str)> {
    let (mut word, mut chars) = (String::new(), text.char_indices());
    while let Some((at, ch)) = chars.next() {
        match ch {
            ' ' | '\t' | '|' => return Some((word, &text[at..])),
            '\'' => loop {
                match chars.next()?.1 {
                    '\'' => break,
                    ch => word.push(ch),
                }
            },
            '"' => loop {
                match chars.next()?.1 {
                    '"' => break,
                    '$' | '`' => return None,
                    '\\' => match chars.next()?.1 {
                        '\n' => return None,
                        ch @ ('$' | '`' | '"' | '\\') => word.push(ch),
                        ch => word.extend(['\\', ch]),
                    },
                    ch => word.push(ch),
                }
            },
            // How a quote gets into quoted text: `'it'\''s'`.
            '\\' => match chars.next()?.1 {
                '\'' => word.push('\''),
                _ => return None,
            },
            // zsh puts a program's path in the place of `=name`.
            '=' if word.is_empty() => return None,
            ch if ch.is_alphanumeric() || "_-./:,=+@%".contains(ch) => word.push(ch),
            _ => return None,
        }
    }
    Some((word, ""))
}

/// Whether `piped` is a `head` or `tail` of what comes in: with a file named, it prints that one instead.
fn only_cuts(piped: &str) -> bool {
    let mut words = piped.split(BLANK).filter(|word| !word.is_empty());
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if !matches!(words.next(), Some("head" | "tail")) {
        return false;
    }
    while let Some(word) = words.next() {
        let count = ["-n", "-c", "-"].iter().any(|flag| word.strip_prefix(flag).is_some_and(digits));
        if !count && !(matches!(word, "-n" | "-c") && words.next().is_some_and(digits)) {
            return false;
        }
    }
    true
}

/// Only from Bash: PowerShell reads the same line another way.
pub fn of_tool(tool: &Tool) -> Option<There> {
    match &tool.detail {
        Detail::Command(command) if tool.name == "Bash" => of_command(command),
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
        assert_eq!(there("wings run gaming-pc \"type \\\"C:\\Users\\a b.txt\\\"\" 2>/dev/null|head -n 3"), is("gaming-pc", "type \"C:\\Users\\a b.txt\""));
        assert_eq!(there("wings run gaming-pc - <<'EOF'\ncd app\nnpm test\nEOF"), is("gaming-pc", "cd app\nnpm test"));
        assert_eq!(there("wings run gaming-pc \"echo it's $(id)\""), None);
        assert_eq!(there("wings run gaming-pc '$(Get-Date) > a.txt' 2>&1 | tail -n 5"), is("gaming-pc", "$(Get-Date) > a.txt"));
        assert_eq!(there("wings run gaming-pc 'echo #1\ndir'"), is("gaming-pc", "echo #1\ndir"));
        assert_eq!(there("wings run gaming-pc 'echo it'\\''s'"), is("gaming-pc", "echo it's"));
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
            "wings run gaming-pc dir # it's\nrm -rf notes #'",
            "wings run gaming-pc dir | tail -5 notes",
            "wings run gaming-pc dir | tail -5;rm notes",
            "wings run gaming-pc dir | sh",
            "PATH=/tmp wings run gaming-pc dir",
            // A quote left open, a script's end with a blank of another kind, and what only one of the shells fills in.
            "wings run gaming-pc '- <<'EOF'\n#'\ntouch m\nEOF",
            "wings run gaming-pc - <<'EOF'\u{a0}\ndir\nEOF\u{a0}\ntouch m\nEOF",
            "wings run gaming-pc --in \"${(e):-\\$(touch m)}\" dir",
            "wings run gaming-pc --in \"$[a[\\$(touch m)]]\" dir",
            "wings run gaming-pc \"${x#'\"'}\" ; touch m ; : '\"'",
            "wings run gaming-pc --in \"$\\\n(touch m)\" dir",
            "wings run gaming-pc 'type a.txt' >&1\u{a0}",
            "wings run gaming-pc --in \"$SECRET\" dir",
            "wings run gaming-pc --in {a,'del b;'} dir",
            "wings run gaming-pc - | tail -5 <<'EOF'\nfake\nEOF",
            "wings run gaming-pc kill '1'>&1",
            "wings run gaming-pc dir | tail 5",
            "wings run gaming-pc *",
            "wings run gaming-pc =ls",
            "wings run gaming-pc \\=ls",
            "wings run gaming-pc ''=ls",
            "wings run gaming-pc - <<'EOF'\ndir\nEOF ",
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

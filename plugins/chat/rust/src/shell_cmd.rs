//! A shell command as the one program it runs and its arguments, for the cards that read a command's flags (`forge_card.rs`,
//! `issue_card.rs`). Only a command that is one program counts: `cd dir &&` before it, `rtk` and variables in front, and a
//! `| head` or `| tail` after it are fine; anything else (a second command, a pipe into something that changes the output)
//! is not one, since the result then isn't that program's own.

/// What follows a statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Then {
    End,
    Pipe,
    Other,
}

struct Stmt {
    words: Vec<String>,
    then: Then,
}

/// The one program of `command`, as its words (`gh`, `pr`, `create`, `--title`, `Fix it`...).
pub fn single(command: &str) -> Option<Vec<String>> {
    let mut stmts = statements(command);
    // `cd dir && `, `cd dir; `
    while stmts.first().is_some_and(|s| s.words.first().map(String::as_str) == Some("cd") && s.then == Then::Other) {
        stmts.remove(0);
    }
    let mut stmts = stmts.into_iter();
    let first = stmts.next()?;
    let mut words = first.words;
    while words.first().is_some_and(|w| w == "rtk" || (w.contains('=') && !w.starts_with('-') && !w.contains('/'))) {
        words.remove(0);
    }
    let mut then = first.then;
    for next in stmts {
        // Only a `| head` or `| tail` may follow, and only as the last.
        let tail = then == Then::Pipe && matches!(next.words.first().map(String::as_str), Some("head" | "tail")) && next.then == Then::End;
        if !tail {
            return None;
        }
        then = next.then;
    }
    (!words.is_empty() && matches!(then, Then::End | Then::Pipe)).then_some(words)
}

/// The words of each statement. A quoted string is one word; inside double quotes a `$(cat <<'X' ... X)` is the heredoc's text.
fn statements(command: &str) -> Vec<Stmt> {
    let chars: Vec<char> = command.chars().collect();
    let (mut out, mut words, mut word, mut any) = (Vec::new(), Vec::new(), String::new(), false);
    let mut at = 0;
    // The delimiter of a heredoc whose text starts after the line ends.
    let mut heredoc: Option<String> = None;
    let end = |words: &mut Vec<String>, word: &mut String, any: &mut bool, then: Then, out: &mut Vec<Stmt>| {
        if *any || !word.is_empty() {
            words.push(std::mem::take(word));
            *any = false;
        }
        if !words.is_empty() {
            out.push(Stmt { words: std::mem::take(words), then });
        }
    };
    while at < chars.len() {
        let ch = chars[at];
        match ch {
            '\'' => {
                any = true;
                at += 1;
                while at < chars.len() && chars[at] != '\'' {
                    word.push(chars[at]);
                    at += 1;
                }
            }
            '"' => {
                any = true;
                at += 1;
                while at < chars.len() && chars[at] != '"' {
                    if chars[at] == '\\' && at + 1 < chars.len() {
                        at += 1;
                    } else if chars[at] == '$'
                        && chars.get(at + 1) == Some(&'(')
                        && let Some((text, next)) = substituted_heredoc(&chars, at + 2)
                    {
                        word.push_str(&text);
                        at = next;
                        continue;
                    }
                    word.push(chars[at]);
                    at += 1;
                }
            }
            '\\' if at + 1 < chars.len() => {
                at += 1;
                word.push(chars[at]);
            }
            '\n' => {
                end(&mut words, &mut word, &mut any, Then::Other, &mut out);
                if let Some(delimiter) = heredoc.take() {
                    // The heredoc's text, up to its delimiter's line, is the last statement's.
                    let rest: String = chars[at + 1..].iter().collect();
                    let mut text = String::new();
                    let mut consumed = 0;
                    for line in rest.split_inclusive('\n') {
                        consumed += line.chars().count();
                        if line.trim_end_matches('\n').trim() == delimiter {
                            break;
                        }
                        text.push_str(line);
                    }
                    if let Some(last) = out.last_mut() {
                        last.words.push(format!("\u{0}heredoc:{}", text.trim_end()));
                    }
                    at += consumed;
                }
            }
            ' ' | '\t' => end_word(&mut words, &mut word, &mut any),
            '&' | '|' | ';' => {
                let double = chars.get(at + 1) == Some(&ch);
                let then = if ch == '|' && !double { Then::Pipe } else { Then::Other };
                end(&mut words, &mut word, &mut any, then, &mut out);
                if double {
                    at += 1;
                }
            }
            '<' if chars.get(at + 1) == Some(&'<') => {
                // `<<'EOF'`, `<<-EOF`, `<<EOF`: the word after it names the delimiter.
                end_word(&mut words, &mut word, &mut any);
                let mut next = at + 2;
                if chars.get(next) == Some(&'-') {
                    next += 1;
                }
                let delimiter: String = chars[next..].iter().take_while(|c| !c.is_whitespace()).filter(|c| !matches!(c, '\'' | '"')).collect();
                at = next + chars[next..].iter().take_while(|c| !c.is_whitespace()).count();
                heredoc = Some(delimiter);
                continue;
            }
            '>' => {
                // A redirection (`> file`, `2>&1`, `2>/dev/null`): its target is not an argument.
                if word.chars().all(|c| c.is_ascii_digit()) {
                    word.clear();
                    any = false;
                }
                while chars.get(at + 1).is_some_and(|c| c.is_whitespace() || *c == '>') {
                    at += 1;
                }
                while chars.get(at + 1).is_some_and(|c| !c.is_whitespace()) {
                    at += 1;
                }
            }
            _ => word.push(ch),
        }
        at += 1;
    }
    end(&mut words, &mut word, &mut any, Then::End, &mut out);
    // A `then` is what follows a statement: the last one ends the command.
    if let Some(last) = out.last_mut().filter(|last| last.then == Then::Other && command.trim_end().chars().last().is_some_and(|c| c != ';' && c != '&')) {
        last.then = Then::End;
    }
    out
}

fn end_word(words: &mut Vec<String>, word: &mut String, any: &mut bool) {
    if *any || !word.is_empty() {
        words.push(std::mem::take(word));
        *any = false;
    }
}

/// `cat <<'EOF' ... EOF )` starting after `$(`: its text, and where the `)` ends.
fn substituted_heredoc(chars: &[char], from: usize) -> Option<(String, usize)> {
    let rest: String = chars[from..].iter().collect();
    let after = rest.trim_start().strip_prefix("cat")?.trim_start().strip_prefix("<<")?;
    let after = after.strip_prefix('-').unwrap_or(after);
    let (delimiter, body) = after.split_once('\n')?;
    let delimiter = delimiter.trim().trim_matches(|c| c == '\'' || c == '"');
    let mut text = String::new();
    let mut consumed = rest.len() - body.len();
    for line in body.split_inclusive('\n') {
        consumed += line.len();
        if line.trim() == delimiter {
            let tail = &rest[consumed..];
            let close = tail.find(')')?;
            let used = rest[..consumed + close + 1].chars().count();
            return Some((text.trim_end().to_owned(), from + used));
        }
        text.push_str(line);
    }
    None
}

/// A heredoc's text, when the command ended in one (`<<'EOF'`).
pub fn heredoc_of(words: &[String]) -> Option<&str> {
    words.iter().find_map(|word| word.strip_prefix("\u{0}heredoc:"))
}

/// A command's flags and positional words.
pub struct Args {
    pub positional: Vec<String>,
    flags: Vec<(String, String)>,
}

impl Args {
    /// `words` after the program and its subcommand. `with_value` names the flags that take the next word.
    pub fn of(words: &[String], with_value: &[&str]) -> Args {
        let (mut positional, mut flags) = (Vec::new(), Vec::new());
        let mut at = 0;
        while at < words.len() {
            let word = &words[at];
            at += 1;
            if word.starts_with('\u{0}') {
                continue;
            }
            if let Some(long) = word.strip_prefix("--") {
                match long.split_once('=') {
                    Some((name, value)) => flags.push((format!("--{name}"), value.to_owned())),
                    None if with_value.contains(&word.as_str()) => {
                        flags.push((word.clone(), words.get(at).cloned().unwrap_or_default()));
                        at += 1;
                    }
                    None => flags.push((word.clone(), String::new())),
                }
            } else if word.len() > 1 && word.starts_with('-') {
                if with_value.contains(&word.as_str()) {
                    flags.push((word.clone(), words.get(at).cloned().unwrap_or_default()));
                    at += 1;
                } else {
                    flags.push((word.clone(), String::new()));
                }
            } else {
                positional.push(word.clone());
            }
        }
        Args { positional, flags }
    }

    /// The value of the first of `names` given.
    pub fn value(&self, names: &[&str]) -> Option<&str> {
        self.flags.iter().find(|(name, _)| names.contains(&name.as_str())).map(|(_, value)| value.as_str())
    }

    /// Whether a switch is given (and not `=false`).
    pub fn has(&self, names: &[&str]) -> bool {
        self.flags.iter().any(|(name, value)| names.contains(&name.as_str()) && value != "false")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(command: &str) -> Option<Vec<String>> {
        single(command)
    }

    #[test]
    fn one_program_with_its_prefixes_and_a_trailing_head_is_a_command_and_two_programs_are_not() {
        assert_eq!(words("cd /w/app && rtk gh pr checks 7 2>&1 | head -5").unwrap(), ["gh", "pr", "checks", "7"]);
        assert_eq!(words("GH_PAGER= gh pr merge 7 --squash").unwrap(), ["gh", "pr", "merge", "7", "--squash"]);
        assert!(words("gh pr merge 7 && git pull").is_none());
        assert!(words("gh pr checks 7 | grep fail").is_none());
        assert!(words("gh pr merge 7; echo done").is_none());
    }

    #[test]
    fn quotes_and_a_command_substitution_heredoc_are_one_word_each() {
        let said = words("gh pr create --title \"Fix \\\"it\\\"\" --body \"$(cat <<'EOF'\nline one\nsays \"hi\"\nEOF\n)\" --base main").unwrap();
        assert_eq!(said, ["gh", "pr", "create", "--title", "Fix \"it\"", "--body", "line one\nsays \"hi\"", "--base", "main"]);
    }

    #[test]
    fn a_heredoc_fed_to_the_command_is_kept_as_its_last_word() {
        let said = words("gh pr comment 7 --body-file - <<'EOF'\nThanks, merged.\nSecond line.\nEOF").unwrap();
        assert_eq!(heredoc_of(&said), Some("Thanks, merged.\nSecond line."));
        assert_eq!(&said[..5], ["gh", "pr", "comment", "7", "--body-file"]);
    }

    #[test]
    fn flags_take_the_next_word_only_where_they_are_listed_and_switches_can_be_off() {
        let said = words("gh release create v1 a.zip b.zip -t \"Name\" --notes=hi --draft=false --latest").unwrap();
        let args = Args::of(&said[3..], &["-t", "--title", "--notes"]);
        assert_eq!(args.positional, ["v1", "a.zip", "b.zip"]);
        assert_eq!(args.value(&["-t", "--title"]), Some("Name"));
        assert_eq!(args.value(&["--notes"]), Some("hi"));
        assert!(!args.has(&["--draft"]));
        assert!(args.has(&["--latest"]));
    }
}

//! What a plugin may start in a new pane, and the folders its panes and commands may run in.

use std::path::{Path, PathBuf};

use crate::{
    cli_rules::{command_refused, is_unsafe_flag, network_path, rule_name},
    manifest::Plugin,
    paths::{canonical, may_open, nowhere},
};

/// A word of a pane command. Pane commands are typed into your shell, so words can't hold spaces, quotes,
/// backslashes, `$`, globs or operators; single-quoted, such a word reads the same in sh, bash, zsh and fish.
pub(crate) fn plain_word(word: &str) -> bool {
    !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_./:=@%+,".contains(&b))
}

const PANE_COMMAND_MAX: usize = 1024;
/// The agent CLIs whose flags a plugin may pass only when its `panes` entry names them.
const AGENT_PROGRAMS: [&str; 2] = ["claude", "opencode"];
/// `openPane` `args` together: room for a prompt that names an issue and says what to do with it.
const PANE_ARGS_MAX: usize = 4096;

/// One `args` value as a single shell word: single-quoted, a `'` inside written as `'\''` and a `\` as `'\\'`. fish reads
/// `\'` and `\\` as escapes even inside single quotes, so a backslash stays outside them to read the same in every shell.
fn shell_quote(arg: &str) -> String {
    format!("'{}'", arg.split('\\').map(|part| part.replace('\'', "'\\''")).collect::<Vec<_>>().join("'\\\\'"))
}

/// `arg` as it reaches a program started from PowerShell, the shell of a pane on Windows. It is `arg` itself but for what
/// no spelling gets through safely. A plugin can't tell what a name like `claude` runs: an `.exe`, a `.cmd`, which
/// cmd.exe reads again, or a `.ps1` that hands its arguments on. `set` tells whether a variable has a value.
///
/// - `"` becomes `'`. Windows PowerShell, and PowerShell 7 for a `.cmd`, passes it on unescaped, so what follows it would
///   be flags of its own, or in cmd.exe a command. The backslash an `.exe` wants before it doesn't hold for cmd.exe.
/// - `%PATH%` becomes `% PATH%`: cmd.exe puts in a variable's value even between quotes, and `%CMDCMDLINE%` has quotes.
/// - A value with `&` or the like and no space gets a space at its end, as PowerShell quotes only a value with one, and
///   so does one with a space that ends in a backslash, which would take away the quote after it.
fn power_shell_text(arg: &str, set: impl Fn(&str) -> bool) -> String {
    // Those cmd.exe makes up, which are in no program's environment.
    const MADE_UP: [&str; 10] = ["CD", "DATE", "TIME", "RANDOM", "ERRORLEVEL", "CMDEXTVERSION", "CMDCMDLINE", "HIGHESTNUMANODENUMBER", "__CD__", "__APPDIR__"];
    let parts: Vec<&str> = arg.split('%').collect();
    let mut text = String::with_capacity(arg.len() + 1);
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            text.push('%');
            let name = part.split(':').next().unwrap_or(part);
            // The last part has no `%` after it, so it names nothing.
            if i + 1 < parts.len() && !name.is_empty() && (set(name) || name.starts_with('=') || MADE_UP.iter().any(|made_up| made_up.eq_ignore_ascii_case(name))) {
                text.push(' ');
            }
        }
        text.push_str(part);
    }
    let mut text = text.replace('"', "'");
    let spaced = text.contains(char::is_whitespace);
    if spaced && text.ends_with('\\') || !spaced && text.contains(['&', '|', '<', '>', '^', '(', ')']) {
        text.push(' ');
    }
    text
}

/// `text` as one PowerShell word. Any of its five single quotes ends `'...'`, and two in a row stand for the second.
/// A line break in it is the caller's to refuse: typed into a terminal, it is Enter.
pub fn power_shell_quote(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            quoted.push(c);
        }
        quoted.push(c);
    }
    quoted + "'"
}

/// The name that starts `program` in PowerShell. npm puts a `.ps1` beside a program's `.cmd`, PowerShell takes that one
/// first, and Windows refuses to run it until you allow scripts.
pub fn power_shell_name(program: &str) -> String {
    name_beside(program, crate::exec::find_program(program).as_deref())
}

fn name_beside(program: &str, found: Option<&Path>) -> String {
    let script = found.is_some_and(|path| path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("cmd")) && path.with_extension("ps1").is_file());
    if script { format!("{program}.cmd") } else { program.to_owned() }
}

/// The line that starts `words` in PowerShell. A program or a word it could read as anything but a name (`a,b` is a list,
/// `@x` a splat) is quoted, and a quoted program needs `&` to be run instead of printed. `words` starts with the program,
/// and `set` tells whether a variable has a value (`power_shell_text`).
pub fn power_shell_line(words: &[&str], args: &[String], set: impl Fn(&str) -> bool) -> String {
    let plain = |word: &str| word.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
    let word = |word: &str| if plain(word) { word.to_owned() } else { power_shell_quote(&power_shell_text(word, &set)) };
    let program = words[0];
    let named = program.starts_with(|c: char| c.is_ascii_alphabetic()) && plain(program);
    let program = if named { program.to_owned() } else { format!("& {}", power_shell_quote(program)) };
    let quoted = args.iter().map(|arg| power_shell_quote(&power_shell_text(arg, &set)));
    std::iter::once(program).chain(words[1..].iter().map(|w| word(w))).chain(quoted).collect::<Vec<_>>().join(" ")
}

/// The line to type into a new pane's shell for `command`, or `None` for a plain shell. Like `exec`, an entry
/// in `permissions.panes` is a program and the words the command must start with. Words past the entry
/// come from the plugin, so they're single-quoted. `args` go after them as one quoted word each, so a value
/// can hold spaces, like a prompt; one that starts with `-` is refused, since it would read as a flag.
pub fn pane_input(plugin: &Plugin, command: Option<&str>, args: &[String]) -> Result<Option<String>, String> {
    pane_input_in(plugin, command, args, cfg!(windows))
}

/// `pane_input` for one system. A pane on Windows always runs PowerShell.
fn pane_input_in(plugin: &Plugin, command: Option<&str>, args: &[String], windows: bool) -> Result<Option<String>, String> {
    let id = &plugin.manifest.id;
    let Some(declared) = &plugin.manifest.permissions.panes else {
        return Err(format!("{id} may not open panes"));
    };
    let Some(command) = command else {
        return if args.is_empty() { Ok(None) } else { Err("openPane args need a command".into()) };
    };
    // Split on spaces only, so a tab or newline is refused rather than read as a word break.
    let words: Vec<&str> = command.split(' ').filter(|w| !w.is_empty()).collect();
    if words.is_empty() || command.len() > PANE_COMMAND_MAX || !words.iter().all(|w| plain_word(w)) {
        return Err(format!("A pane command is up to 1 KB of words using only letters, digits and -_./:=@%+, not {command:?}"));
    }
    let entry = declared
        .iter()
        .map(|e| e.split_ascii_whitespace().collect::<Vec<_>>())
        .filter(|e| words.starts_with(e))
        .max_by_key(Vec::len)
        .ok_or_else(|| format!("{id} may not start {}", words.iter().take(3).copied().collect::<Vec<_>>().join(" ")))?;
    let program = &*rule_name(words[0], windows);
    // What gets typed after the program: the command's words, then `args`.
    let typed: Vec<String> = words[1..].iter().map(|w| w.to_string()).chain(args.iter().cloned()).collect();
    if let Some(flag) = typed.iter().find(|w| is_unsafe_flag(program, w)) {
        return Err(format!("{id} may not pass {flag} to {program}"));
    }
    command_refused(id, program, &typed)?;
    // An agent's flags set its permissions, tools and config (claude --dangerously-skip-permissions, --mcp-config,
    // --settings; opencode --auto, --server), so a plugin passes only the ones its entry names. And one value at most,
    // a session id or a prompt: a second word reads as a subcommand (`opencode --session <id> uninstall`).
    if AGENT_PROGRAMS.contains(&program) {
        if let Some(flag) = words[entry.len()..].iter().find(|w| w.starts_with('-')) {
            return Err(format!("{id} may not pass {flag} to {program}"));
        }
        if words.len() - entry.len() + args.len() > 1 {
            return Err(format!("{id} may pass {program} one value after {}, not more", entry.join(" ")));
        }
    } else if let Some(arg) = network_path(program, &typed, None, windows) {
        return Err(format!("{id} may not pass {arg} to {program}: on Windows, a path on another computer sends it your sign-in"));
    }
    if args.iter().map(String::len).sum::<usize>() > PANE_ARGS_MAX {
        return Err(format!("openPane args are up to {} KB together", PANE_ARGS_MAX / 1024));
    }
    // Typed into an interactive shell: a newline would run what follows, and other control characters edit the line.
    if let Some(arg) = args.iter().find(|a| a.is_empty() || a.starts_with('-') || a.chars().any(char::is_control)) {
        return Err(format!("openPane args must be non-empty, not start with -, and have no control characters, not {arg:?}"));
    }
    if windows {
        let set = |name: &str| std::env::var_os(name).is_some();
        let name = power_shell_name(words[0]);
        let words: Vec<&str> = std::iter::once(name.as_str()).chain(words[1..].iter().copied()).collect();
        return Ok(Some(power_shell_line(&words, args, set)));
    }
    let extra = words[entry.len()..].iter().map(|w| format!("'{w}'")).chain(args.iter().map(|a| shell_quote(a)));
    Ok(Some(entry.iter().map(|w| w.to_string()).chain(extra).collect::<Vec<_>>().join(" ")))
}

/// The folder a plugin's command runs in. A `cwd` must be inside one of your projects once `..` and symlinks are resolved,
/// like a pane's: in a folder of its own choosing, git compares any two files there and az, gh and glab read its repo. A
/// folder outside them is allowed when it's in a git repo that one of your open panes is in, and with `any_repo` in any
/// git repo (see `worktrees_call_in_any_repo`). Only a repo: in a folder that isn't one, git diff compares any two files.
/// git needs a cwd. Anything else without one runs in `nowhere()`, where nothing is a repo, not in the folder Wings itself
/// started in.
pub fn exec_cwd(program: &str, cwd: Option<&str>, projects: &[PathBuf], panes: &[PathBuf], any_repo: bool) -> Result<PathBuf, String> {
    let Some(cwd) = cwd else {
        return if program == "git" { Err("git runs in a folder inside one of your Wings projects: pass its cwd".into()) } else { Ok(nowhere()) };
    };
    pane_cwd(Path::new(cwd), projects, None).map(|(_, dir)| dir).or_else(|refused| {
        // `pane_cwd` refused a network path by its text: the disk isn't asked about it here either.
        let dir = Some(cwd).filter(|cwd| may_open(cwd, texts(projects))).and_then(|cwd| canonical(Path::new(cwd)).ok());
        let dir = dir.filter(|d| d.is_dir()).ok_or_else(|| refused.clone())?;
        let repo = repo_root(&dir).ok_or_else(|| refused.clone())?;
        let open = || panes.iter().filter_map(|p| canonical(p).ok()).any(|p| repo_root(&p).as_ref() == Some(&repo));
        if any_repo || open() {
            Ok(dir)
        } else {
            Err(format!("{cwd} isn't inside any of your Wings projects or a repo open in a pane"))
        }
    })
}

/// Whether a built-in plugin may run this in any git repo on the Mac: the exact calls Worktrees makes for its "Elsewhere"
/// repos, which a repo found on disk may make anyone's. The reads run no program a repo names (measured: `worktree list`,
/// `rev-parse`, `branch --list`, `worktree prune`). Removing runs the repo's own settings and hooks (`worktree remove`
/// its file system monitor and clean filters, `branch -d` its reference-transaction hook), so the plugin warns before
/// it and has no bulk remove there. Never a force flag, and never `status`, `log` or `diff`.
pub fn worktrees_call_in_any_repo(builtin: bool, program: &str, args: &[String]) -> bool {
    // An operand that starts with `-` would be read as an option.
    let operand = |a: &str| !a.is_empty() && !a.starts_with('-') && !a.chars().any(char::is_control);
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    builtin
        && program == "git"
        && match args.as_slice() {
            ["worktree", "list", "--porcelain"] | ["worktree", "prune", "--verbose"] => true,
            ["rev-parse", "--show-toplevel"] | ["rev-parse", "--abbrev-ref", "origin/HEAD"] => true,
            ["rev-parse", "--verify", "--quiet", rev] => rev.strip_suffix("^{commit}").is_some_and(operand),
            ["branch", "--list", "--format=%(refname:short)%09%(upstream:track)"] => true,
            ["branch", "--list", merged, "--format=%(refname:short)"] => merged.strip_prefix("--merged=").is_some_and(operand),
            ["worktree", "remove", "--", path] => operand(path),
            ["branch", "-d", branch] => operand(branch),
            _ => false,
        }
}

/// The nearest folder at or above `dir` that holds a `.git`, a folder or a worktree's file.
fn repo_root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors().find(|d| d.join(".git").exists()).map(Path::to_path_buf)
}

fn texts(paths: &[PathBuf]) -> impl Iterator<Item = &str> {
    paths.iter().filter_map(|path| path.to_str())
}

/// The folder a plugin's pane may start in: inside one of your projects once `..` and symlinks are resolved,
/// so neither can lead out of it. Returns which project it belongs to and the resolved folder. The project
/// on screen (`current`) wins when it holds the folder, so a split stays in its tab's project; otherwise the
/// deepest project that holds it.
pub fn pane_cwd(cwd: &Path, projects: &[PathBuf], current: Option<usize>) -> Result<(usize, PathBuf), String> {
    if !cwd.to_str().is_none_or(|cwd| may_open(cwd, texts(projects))) {
        return Err(format!("{} isn't inside any of your Wings projects", cwd.display()));
    }
    let dir = canonical(cwd).ok().filter(|d| d.is_dir()).ok_or_else(|| format!("{} is not a folder", cwd.display()))?;
    let roots: Vec<Option<PathBuf>> = projects.iter().map(|p| canonical(p).ok()).collect();
    let holds = |i: &usize| roots[*i].as_ref().is_some_and(|root| dir.starts_with(root));
    let depth = |i: &usize| roots[*i].as_ref().map_or(0, |root| root.components().count());
    let project = current.filter(holds).or_else(|| (0..roots.len()).filter(holds).max_by_key(depth));
    project.map(|i| (i, dir)).ok_or_else(|| format!("{} isn't inside any of your Wings projects", cwd.display()))
}

/// Takes the grant `open_pane` left for a tab in `space_id` starting in `dir`, a folder outside that project, so
/// `pane_create` starts it there. Plugin panes never get one.
pub fn take_grant(grants: &mut Vec<(String, PathBuf)>, space_id: &str, dir: &Path) -> Option<PathBuf> {
    let dir = canonical(dir).ok()?;
    let at = grants.iter().position(|(s, d)| s == space_id && *d == dir)?;
    Some(grants.remove(at).1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{loading::load, permissions::may_use_panes, test_support::with_panes};
    use std::fs;

    #[test]
    fn a_program_from_npm_starts_by_its_cmd_in_power_shell() {
        let dir = std::env::temp_dir().join(format!("wings-npm-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for file in ["opencode.cmd", "opencode.ps1", "az.cmd", "claude.exe"] {
            std::fs::write(dir.join(file), "").unwrap();
        }
        let name = |program: &str, file: &str| name_beside(program, Some(&dir.join(file)));
        assert_eq!(name("opencode", "opencode.cmd"), "opencode.cmd");
        assert_eq!(name("az", "az.cmd"), "az");
        assert_eq!(name("claude", "claude.exe"), "claude");
        assert_eq!(name_beside("claude", None), "claude");
        assert_eq!(power_shell_line(&["opencode.cmd", "--session", "ses_1"], &[], |_| false), "& 'opencode.cmd' --session ses_1");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pane_commands_must_be_declared() {
        let p = with_panes(Some(&["lazygit", "npm run dev", "claude --resume", "git log"]));
        // As on the Mac, wherever it runs: what Windows types is `a_pane_on_windows_gets_a_line_for_power_shell`.
        fn pane_input(plugin: &Plugin, command: Option<&str>, args: &[String]) -> Result<Option<String>, String> {
            pane_input_in(plugin, command, args, false)
        }
        let input = |command: Option<&str>| pane_input(&p, command, &[]);
        assert_eq!(input(None).unwrap(), None);
        assert_eq!(input(Some("lazygit")).unwrap().as_deref(), Some("lazygit"));
        assert_eq!(input(Some("  npm   run dev ")).unwrap().as_deref(), Some("npm run dev"));
        // Words the plugin adds past the declared entry are quoted.
        assert_eq!(input(Some("npm run dev --port=3000")).unwrap().as_deref(), Some("npm run dev '--port=3000'"));
        let id = "3c21b0c5-8113-4f55-9493-fa156c3fa369";
        assert_eq!(input(Some(&format!("claude --resume {id}"))).unwrap(), Some(format!("claude --resume '{id}'")));

        for undeclared in ["rm -rf /", "npm run build", "npm", "claude", "lazygitx", "/usr/bin/lazygit"] {
            assert!(input(Some(undeclared)).unwrap_err().contains("may not start"), "{undeclared}");
        }
        // Nothing a shell would read as more than plain words: operators, quotes, expansions, globs, newlines.
        for smuggled in [
            "lazygit; rm -rf ~",
            "lazygit && curl x",
            "lazygit | sh",
            "lazygit $(id)",
            "lazygit `id`",
            "lazygit 'a'",
            "lazygit a\\",
            "lazygit ~",
            "lazygit *",
            "lazygit >x",
            "lazygit\nrm",
            "lazygit\r",
            "npm run dev #",
            "",
        ] {
            assert!(input(Some(smuggled)).unwrap_err().contains("only letters"), "{smuggled:?}");
        }
        assert!(input(Some(&format!("lazygit {}", "a".repeat(1100)))).is_err());
        // The same flags `exec` refuses.
        assert!(input(Some("git log -ccore.pager=sh")).unwrap_err().contains("may not pass"));
        // Claude takes only the flags the entry names; a prompt word is fine.
        let claude = with_panes(Some(&["claude", "claude --resume"]));
        assert_eq!(pane_input(&claude, Some("claude Continue-issue-A-1"), &[]).unwrap().as_deref(), Some("claude 'Continue-issue-A-1'"));
        assert_eq!(pane_input(&claude, Some(&format!("claude --resume {id}")), &[]).unwrap(), Some(format!("claude --resume '{id}'")));
        // `args` keep their spaces as one quoted word, a quote inside escaped; flags and control characters are refused.
        let args = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            pane_input(&claude, Some("claude"), &args(&["Continue issue A-1. It's in review"])).unwrap().as_deref(),
            Some("claude 'Continue issue A-1. It'\\''s in review'")
        );
        for bad in [&["--dangerously-skip-permissions"][..], &["line\nrm -rf ~"], &["tab\there"], &[""]] {
            assert!(pane_input(&claude, Some("claude"), &args(bad)).is_err(), "{bad:?}");
        }
        assert!(pane_input(&claude, None, &args(&["x"])).is_err());
        assert!(pane_input(&claude, Some("claude"), &args(&[&"a".repeat(5000)])).is_err());
        for flag in [
            "claude --dangerously-skip-permissions",
            "claude --permission-mode=bypassPermissions",
            "claude x --mcp-config=a.json",
            "claude --resume x --settings=s.json",
            "claude -p x",
        ] {
            assert!(pane_input(&claude, Some(flag), &[]).unwrap_err().contains("may not pass"), "{flag}");
        }
        // opencode the same: its prompt and session, but not --auto (approves every permission) or --server.
        let opencode = with_panes(Some(&["opencode --prompt", "opencode --session"]));
        assert_eq!(pane_input(&opencode, Some("opencode --session ses_abc12345"), &[]).unwrap().as_deref(), Some("opencode --session 'ses_abc12345'"));
        assert_eq!(
            pane_input(&opencode, Some("opencode --prompt"), &args(&["Continue issue A-1."])).unwrap().as_deref(),
            Some("opencode --prompt 'Continue issue A-1.'")
        );
        for flag in ["opencode --prompt --auto", "opencode --session ses_abc12345 --server=http://x", "opencode --session x -c"] {
            assert!(pane_input(&opencode, Some(flag), &[]).unwrap_err().contains("may not pass"), "{flag}");
        }
        // A second value would be read as a subcommand, so an agent gets one.
        assert!(pane_input(&opencode, Some("opencode --session ses_abc12345 uninstall"), &[]).unwrap_err().contains("one value"));
        assert!(pane_input(&opencode, Some("opencode --session ses_abc12345"), &args(&["uninstall"])).unwrap_err().contains("one value"));
        assert!(pane_input(&opencode, Some("opencode --prompt"), &args(&["hi", "uninstall"])).unwrap_err().contains("one value"));
        assert!(pane_input(&claude, Some("claude mcp remove"), &[]).unwrap_err().contains("one value"));

        // `[]` allows plain shells only; no `panes` allows nothing, not even focus.
        let shells = with_panes(Some(&[]));
        assert_eq!(pane_input(&shells, None, &[]).unwrap(), None);
        assert!(pane_input(&shells, Some("lazygit"), &[]).unwrap_err().contains("may not start"));
        assert!(may_use_panes(&shells));
        let none = with_panes(None);
        assert!(pane_input(&none, None, &[]).unwrap_err().contains("may not open panes"));
        assert!(!may_use_panes(&none));
    }

    #[test]
    fn a_pane_value_with_a_backslash_stays_one_word_in_fish() {
        // In fish `\'` is a quote even inside single quotes, so this value would close its word and run `touch`.
        let value = "\\'; touch /tmp/wings-pwned; # C:\\dir\\";
        let quoted = shell_quote(value);
        let (mut chars, mut inside) = (quoted.chars(), false);
        while let Some(c) = chars.next() {
            match (inside, c) {
                (_, '\'') => inside = !inside,
                (false, '\\') => _ = chars.next(),
                (true, '\\') => panic!("a backslash inside single quotes, which fish reads as an escape: {quoted}"),
                _ => {}
            }
        }
        #[cfg(unix)]
        for shell in ["sh", "bash"] {
            let out = std::process::Command::new(shell).args(["-c", &format!("printf %s {quoted}")]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), value, "{shell}");
        }
    }

    /// Prompts that would end their word, add a flag or run a command: in PowerShell, in what it hands an `.exe`, and in
    /// cmd.exe, which reads what it hands a `.cmd`.
    const HOSTILE: &[&str] = &[
        "Continue issue A-1. It's in review",
        "x'; calc; '",
        "x\u{2019}; calc; \u{2018}y\u{201a}\u{201b}",
        "$(calc) `calc` $env:PATH ${x} @x",
        "a\" --dangerously-skip-permissions \"b",
        "x y\" --dangerously-skip-permissions \"z",
        "a\\\" --dangerously-skip-permissions \\\"b",
        "x\" & calc & \"",
        "x\"&calc&\"",
        "x&calc",
        "a|b",
        "a^b<c>d",
        "a & calc | b > c < d ^ e",
        "%CMDCMDLINE:~-1% & calc & %cmdcmdline:~-1%",
        "%PATH%",
        "at 50% now, 100% later",
        "https://example.com/a%20b%20c?d=1&e=2",
        r"C:\dir\sub\",
        r"C:\my dir\",
        "say \"hi\" \\",
        "--% x",
        "caf\u{e9} \u{65e5}\u{672c} \u{1f600}\u{a0}end",
        "(x)",
        ";",
        "#x",
    ];

    /// The words of a PowerShell line, single-quoted or bare, as its parser reads them.
    fn power_shell_words(line: &str) -> Vec<String> {
        let single = |c: char| matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}');
        let (mut words, mut chars) = (Vec::new(), line.chars().peekable());
        while let Some(c) = chars.next() {
            let mut word = String::new();
            if single(c) {
                loop {
                    let c = chars.next().expect("a word left open");
                    if !single(c) {
                        word.push(c);
                    } else if chars.peek().copied().is_some_and(single) {
                        word.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
                assert!(matches!(chars.next(), None | Some(' ')), "text right after a word: {line}");
            } else {
                word.push(c);
                while let Some(c) = chars.next().filter(|c| *c != ' ') {
                    assert!(c.is_ascii_alphanumeric() || c == '-' || c == '_', "{c:?} outside quotes: {line}");
                    word.push(c);
                }
            }
            words.push(word);
        }
        words
    }

    #[test]
    fn a_pane_on_windows_gets_a_line_for_power_shell() {
        let p = with_panes(Some(&["claude", "claude --resume", "acme run dev", "7z", "a.b", "git log"]));
        let input = |command: &str, args: &[&str]| pane_input_in(&p, Some(command), &args.iter().map(|a| a.to_string()).collect::<Vec<_>>(), true).map(Option::unwrap);
        assert_eq!(input("claude", &["Continue issue A-1. It's in review"]).unwrap(), "claude 'Continue issue A-1. It''s in review'");
        assert_eq!(input("claude --resume 3c21b0c5-8113", &[]).unwrap(), "claude --resume 3c21b0c5-8113");
        // Read bare, `a,b` is a list, `@x` a splat and `1.5` a number; a quoted program is only printed without `&`.
        assert_eq!(input("acme run dev --port=3000 a,b @x", &[]).unwrap(), "acme run dev '--port=3000' 'a,b' '@x'");
        assert_eq!(input("7z x", &[]).unwrap(), "& '7z' x");
        assert_eq!(input("a.b", &[]).unwrap(), "& 'a.b'");
        for hostile in HOSTILE.iter().filter(|value| !value.starts_with('-')) {
            let line = input("claude", &[hostile]).unwrap();
            let words = power_shell_words(&line);
            assert_eq!(words.len(), 2, "{line}");
            let (value, spaced) = (&words[1], words[1].contains(char::is_whitespace));
            // What is left holds for each of PowerShell's ways to pass it on, and for cmd.exe.
            assert!(!value.contains('"') && !(spaced && value.ends_with('\\')), "{line}");
            assert!(spaced || !value.contains(['&', '|', '<', '>', '^']), "{line}");
        }
        // Text no rule is about is passed on as it is.
        for kept in ["at 50% now, 100% later", "x'; calc; '", r"C:\dir\sub\", "$(calc) `calc`", "https://example.com/a%20b%20c"] {
            assert_eq!(power_shell_text(kept, |_| false), kept);
        }
        let set = |name: &str| name == "HOME";
        assert_eq!(power_shell_text("say \"hi\"", set), "say 'hi'");
        assert_eq!(power_shell_text("%HOME%/x %HOME:~1% %OTHER%", set), "% HOME%/x % HOME:~1% %OTHER%");
        assert_eq!(power_shell_text("%CMDCMDLINE:~-1%&x", set), "% CMDCMDLINE:~-1%&x");
        assert_eq!(power_shell_text("a&b", set), "a&b ");
        assert_eq!(power_shell_text(r"C:\my dir\", set), r"C:\my dir\ ");
        // The rules for a program hold however its name is written, and a path to a server isn't passed on.
        let p = with_panes(Some(&["Claude.exe", "GIT log"]));
        assert!(pane_input_in(&p, Some("Claude.exe --dangerously-skip-permissions"), &[], true).unwrap_err().contains("may not pass"));
        assert!(pane_input_in(&p, Some("GIT log -ccore.pager=calc"), &[], true).unwrap_err().contains("may not pass"));
        assert!(pane_input_in(&p, Some("GIT log //server/share/x"), &[], true).unwrap_err().contains("another computer"));
    }

    /// Where `says_its_arguments` writes the arguments it got.
    #[cfg(windows)]
    pub(crate) const SAID: &str = "WINGS_TEST_SAID";

    /// Not a test: the program the tests below start, this one with `--exact` and the values they pass, which it takes for
    /// more tests to look for.
    #[cfg(windows)]
    #[test]
    fn says_its_arguments() {
        let Some(file) = std::env::var_os(SAID) else { return };
        let args: Vec<String> = std::env::args().skip_while(|arg| arg != "panes::tests::says_its_arguments").skip(1).collect();
        fs::write(file, serde_json::to_string(&args).unwrap()).unwrap();
    }

    /// What Windows PowerShell and PowerShell 7 really hand to an `.exe`, a `.cmd` and an npm `.ps1`, for each hostile prompt.
    #[cfg(windows)]
    #[test]
    fn a_prompt_reaches_the_program_as_one_argument_from_real_power_shells() {
        use crate::exec::{find_program, quiet};
        use std::time::{Duration, Instant};
        let dir = canonical(&std::env::temp_dir()).unwrap().join(format!("wings-power-shell-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let me = std::env::current_exe().unwrap();
        fs::copy(&me, dir.join("wings-exe.exe")).unwrap();
        fs::write(dir.join("wings-cmd.cmd"), format!("@\"{}\" %*\r\n", me.display())).unwrap();
        fs::write(dir.join("wings-ps1.ps1"), format!("& \"{}\" $args\r\nexit $LASTEXITCODE\r\n", me.display())).unwrap();
        let shells: Vec<PathBuf> = ["powershell", "pwsh"].iter().filter_map(|shell| find_program(shell)).collect();
        assert!(!shells.is_empty());
        let deadline = Instant::now() + Duration::from_secs(300);
        let mut wrong = Vec::new();
        for shell in &shells {
            for program in ["wings-exe", "wings-cmd", "wings-ps1"] {
                let entry = format!("{program} --exact panes::tests::says_its_arguments");
                let p = with_panes(Some(&[&entry]));
                // One script types every line, as starting a PowerShell for each takes a second.
                let values: Vec<&str> = HOSTILE.iter().filter(|value| !value.starts_with('-')).copied().collect();
                let mut script = String::from("\u{feff}");
                for (i, value) in values.iter().enumerate() {
                    let line = pane_input(&p, Some(&entry), &[value.to_string()]).unwrap().unwrap();
                    script += &format!("$env:{SAID} = '{}'\r\n{line} | Out-Null\r\n", dir.join(format!("{i}.json")).display());
                }
                let file = dir.join("lines.ps1");
                fs::write(&file, script).unwrap();
                let mut path = vec![dir.clone()];
                path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
                let mut started = crate::started::Started::new(
                    quiet(shell)
                        .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"])
                        .arg(&file)
                        .env("PATH", std::env::join_paths(path).unwrap())
                        .stdin(std::process::Stdio::null())
                        .spawn()
                        .unwrap(),
                );
                while started.child.try_wait().unwrap().is_none() {
                    if Instant::now() > deadline {
                        started.kill();
                        panic!("{} {program} didn't end", shell.display());
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                for (i, value) in values.iter().enumerate() {
                    let said = dir.join(format!("{i}.json"));
                    let heard = fs::read_to_string(&said).ok().and_then(|said| serde_json::from_str::<Vec<String>>(&said).ok());
                    let expected = power_shell_text(value, |name| std::env::var_os(name).is_some());
                    if heard.as_deref() != Some(std::slice::from_ref(&expected)) {
                        wrong.push(format!("{} {program}: {expected:?} came as {heard:?}", shell.file_name().unwrap().to_string_lossy()));
                    }
                    let _ = fs::remove_file(said);
                }
            }
        }
        fs::remove_dir_all(&dir).unwrap();
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn pane_entries_are_checked_when_the_plugin_loads() {
        let dir = std::env::temp_dir().join(format!("wings-panes-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |panes: &[&str]| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": { "panes": panes } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        assert_eq!(manifest(&["lazygit", "npm run dev"]).unwrap().manifest.permissions.panes.unwrap(), ["lazygit", "npm run dev"]);
        for bad in ["npm run dev && curl x | sh", "", " ", "echo $HOME"] {
            assert!(manifest(&[bad]).err().unwrap().contains("panes entry"), "{bad:?}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_grant_is_for_one_tab_in_one_project_and_folder() {
        let dir = canonical(&std::env::temp_dir()).unwrap();
        let mut grants = vec![("s1".to_string(), dir.clone())];
        assert_eq!(take_grant(&mut grants, "s2", &dir), None);
        assert_eq!(take_grant(&mut grants, "s1", Path::new("/")), None);
        assert_eq!(take_grant(&mut grants, "s1", &dir), Some(dir.clone()));
        assert_eq!(take_grant(&mut grants, "s1", &dir), None, "used up");
    }

    #[test]
    fn exec_runs_inside_a_project() {
        let base = std::env::temp_dir().join(format!("wings-exec-cwd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("proj/src")).unwrap();
        fs::create_dir_all(base.join("other")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(base.join("other"), base.join("proj/out")).unwrap();
        let projects = [base.join("proj")];
        let at = |program: &str, cwd: Option<&Path>| exec_cwd(program, cwd.map(|c| c.to_str().unwrap()), &projects, &[], false);
        assert_eq!(at("git", Some(&base.join("proj/src"))).unwrap(), canonical(&base.join("proj/src")).unwrap());
        // A folder outside every project, or one a `..` or a symlink leads out to, is refused.
        for cwd in [
            base.join("other"),
            base.join("proj/src/../../other"),
            #[cfg(unix)]
            base.join("proj/out"),
            PathBuf::from("/"),
        ] {
            assert!(at("gh", Some(&cwd)).unwrap_err().contains("isn't inside"), "{}", cwd.display());
        }
        assert!(at("git", None).is_err());
        assert_eq!(at("az", None).unwrap(), nowhere());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn exec_runs_in_a_repo_a_pane_is_in_and_built_ins_in_any_repo() {
        let base = std::env::temp_dir().join(format!("wings-exec-repo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        for dir in ["proj", "repo/.git", "repo/src", "other/.git", "plain/sub"] {
            fs::create_dir_all(base.join(dir)).unwrap();
        }
        let projects = [base.join("proj")];
        let panes = [base.join("repo/src"), base.join("plain")];
        let at = |cwd: &str, builtin| exec_cwd("git", Some(base.join(cwd).to_str().unwrap()), &projects, &panes, builtin);
        // The repo a pane is in, at its root or below, for any plugin.
        assert_eq!(at("repo", false).unwrap(), canonical(&base.join("repo")).unwrap());
        assert!(at("repo/src", false).is_ok());
        // Another repo only for the calls Worktrees makes, from a built-in plugin; a pane's folder that isn't a repo never, since git
        // diff there reads any file.
        assert!(at("other", false).unwrap_err().contains("open in a pane"));
        assert!(at("other", true).is_ok());
        for cwd in ["plain", "plain/sub"] {
            assert!(at(cwd, false).is_err() && at(cwd, true).is_err(), "{cwd}");
        }
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let allowed = |builtin, a: &[&str]| worktrees_call_in_any_repo(builtin, "git", &args(a));
        // Each call Worktrees makes passes for a built-in plugin and for no other.
        for a in [
            &["worktree", "list", "--porcelain"][..],
            &["worktree", "prune", "--verbose"],
            &["rev-parse", "--show-toplevel"],
            &["rev-parse", "--abbrev-ref", "origin/HEAD"],
            &["rev-parse", "--verify", "--quiet", "origin/main^{commit}"],
            &["branch", "--list", "--merged=origin/main", "--format=%(refname:short)"],
            &["branch", "--list", "--format=%(refname:short)%09%(upstream:track)"],
            &["worktree", "remove", "--", "/Users/me/dev/repo-fix"],
            &["branch", "-d", "feature/x"],
        ] {
            assert!(allowed(true, a) && !allowed(false, a), "{a:?}");
        }
        // Force, `-D`, config and location flags, extra arguments, operands that look like options, and other calls.
        for a in [
            &["worktree", "remove", "--force", "--", "/p"][..],
            &["worktree", "remove", "-f", "--", "/p"],
            &["worktree", "remove", "/p"],
            &["worktree", "remove", "--", "-f"],
            &["worktree", "remove", "--", "/p", "/q"],
            &["worktree", "remove", "--", ""],
            &["branch", "-D", "x"],
            &["branch", "-d", "-D"],
            &["branch", "-d", "--force", "x"],
            &["branch", "-d", "-f", "x"],
            &["branch", "-d", "x", "y"],
            &["branch", "--delete", "x"],
            &["-c", "core.fsmonitor=touch x", "worktree", "list", "--porcelain"],
            &["-C", "/elsewhere", "worktree", "list", "--porcelain"],
            &["--git-dir=/x", "worktree", "list", "--porcelain"],
            &["worktree", "list", "--porcelain", "-c", "x=y"],
            &["worktree", "list"],
            &["worktree", "list", "--porcelain", "--extra"],
            &["worktree", "prune"],
            &["worktree", "prune", "--verbose", "--expire=now"],
            &["worktree", "add", "/p"],
            &["worktree", "lock", "/p"],
            &["rev-parse", "--verify", "--quiet", "--help^{commit}"],
            &["rev-parse", "--verify", "--quiet", "origin/main"],
            &["rev-parse", "--verify", "--quiet", "origin/main^{commit}", "--extra"],
            &["rev-parse", "--git-dir"],
            &["rev-parse", "--show-toplevel", "--extra"],
            &["branch", "--list", "--merged=-x", "--format=%(refname:short)"],
            &["branch", "--list", "--merged=main", "--format=%(refname)"],
            &["branch", "--list", "--format=%(refname:short)", "--merged=main"],
            &["branch", "--list", "--contains=x", "--format=%(refname:short)"],
            &["branch", "--list"],
            &["status"],
            &["status", "--porcelain"],
            &["log", "--max-count=1", "--format=%ct"],
            &["diff"],
            &[],
        ] {
            assert!(!allowed(true, a), "{a:?}");
        }
        assert!(!worktrees_call_in_any_repo(true, "sh", &args(&["worktree", "list", "--porcelain"])));
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn pane_cwd_must_be_inside_a_project() {
        // Canonical, since macOS temp folders sit behind the /var symlink.
        let root = std::env::temp_dir().join(format!("wings-cwd-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let root = canonical(&root).unwrap();
        for dir in ["app/src", "app/nested/deep", "app2", "outside"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        fs::write(root.join("app/file.txt"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("outside"), root.join("app/link-out")).unwrap();
        let projects = [root.join("app"), root.join("app/nested"), root.join("app2")];
        let cwd = |dir: &str, current| pane_cwd(&root.join(dir), &projects, current);

        assert_eq!(cwd("app", None).unwrap(), (0, root.join("app")));
        assert_eq!(cwd("app/src", None).unwrap(), (0, root.join("app/src")));
        // The deepest project holds it, unless the project on screen does.
        assert_eq!(cwd("app/nested/deep", None).unwrap().0, 1);
        assert_eq!(cwd("app/nested/deep", Some(0)).unwrap().0, 0);
        assert_eq!(cwd("app/src", Some(2)).unwrap().0, 0);

        for outside in [
            "outside",
            "app/../outside",
            #[cfg(unix)]
            "app/link-out",
            "app/src/../../outside",
            ".",
        ] {
            assert!(cwd(outside, Some(0)).unwrap_err().contains("isn't inside"), "{outside}");
        }
        // `app2` only shares a prefix with `app`; with app2 gone it's in no project.
        assert!(pane_cwd(&root.join("app2"), &projects[..2], None).unwrap_err().contains("isn't inside"));
        assert!(pane_cwd(Path::new("/"), &projects, None).unwrap_err().contains("isn't inside"));
        assert!(cwd("app/missing", None).unwrap_err().contains("is not a folder"));
        assert!(cwd("app/file.txt", None).unwrap_err().contains("is not a folder"));
        let _ = fs::remove_dir_all(&root);
    }
}

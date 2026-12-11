//! What a tool call looks like once it has an answer: which kind it is (a search, a read, an edit, a test run...), what its
//! result says (parsed from the text Claude Code gave back and from the call's own input), and the small pictures that say it.
//!
//! The chat's rows (`view::step`) and the Live cards (`live_tools`) both draw from here, so a row and a card say the same
//! thing. Nothing here moves, and everything is worked out from the call's stored input and result alone: a row written when
//! a call ended still reads the same when the file has changed or the tests pass later.

use serde_json::json;
use wings_plugin::{
    format::{plural, truncate},
    ui::{Node, icons, meter, muted, row, stack, text},
};

use crate::session::{Detail, Tool, exit_code};

/// What a call is, which decides its icon, its verbs and its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Search,
    Find,
    Read,
    Edit,
    Write,
    Tests,
    Build,
    Script,
    Command,
    List,
    Git,
    Fetch,
    Web,
    Browser,
    Mcp,
    Other,
}

/// Lucide's icons for each kind, on a 24-point grid.
const FILE_TEXT: [&str; 5] = [
    "M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z",
    "M14 2v5a1 1 0 0 0 1 1h5",
    "M10 9H8",
    "M16 13H8",
    "M16 17H8",
];
const FILE_PLUS: [&str; 4] = ["M6 22a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h8a2.4 2.4 0 0 1 1.704.706l3.588 3.588A2.4 2.4 0 0 1 20 8v12a2 2 0 0 1-2 2z", "M14 2v5a1 1 0 0 0 1 1h5", "M9 15h6", "M12 18v-6"];
const FLASK: [&str; 3] = ["M14 2v6a2 2 0 0 0 .245.96l5.51 10.08A2 2 0 0 1 18 22H6a2 2 0 0 1-1.755-2.96l5.51-10.08A2 2 0 0 0 10 8V2", "M6.453 15h11.094", "M8.5 2h7"];
const WRENCH: [&str; 1] = ["M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"];
const TERMINAL: [&str; 2] = ["M12 19h8", "m4 17 6-6-6-6"];
const FOLDER: [&str; 1] = ["M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"];
const GIT_BRANCH: [&str; 3] = ["M15 6a9 9 0 0 0-9 9V3", "M15 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0", "M3 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0"];
const GLOBE: [&str; 3] = ["M12 22a10 10 0 1 0 0-20a10 10 0 0 0 0 20", "M2 12h20", "M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"];
const POINTER: [&str; 2] = ["M12.586 12.586 19 19", "M3.688 3.037a.497.497 0 0 0-.651.651l6.5 15.998a.501.501 0 0 0 .947-.062l1.569-6.083a2 2 0 0 1 1.448-1.479l6.124-1.579a.5.5 0 0 0 .063-.947z"];
pub(crate) const PLUG: [&str; 4] = ["M12 22v-5", "M9 8V2", "M15 8V2", "M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"];

/// The tools whose rows and cards are drawn elsewhere, each in its own way: helpers, the checklist, skills and the rest.
const DRAWN_ELSEWHERE: [&str; 21] = [
    "Task",
    "Agent",
    "Skill",
    "TodoWrite",
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "TaskOutput",
    "TaskStop",
    "Shell",
    "PushNotification",
    "ExitPlanMode",
    "EnterPlanMode",
    "AskUserQuestion",
    "SendUserFile",
    "ScheduleWakeup",
    "CronCreate",
    "CronDelete",
    "CronList",
    "Monitor",
];

/// What the result of a call says, as far as its text lets us tell.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    /// No result yet.
    Pending,
    /// A search: the files with their match counts, most first (`counts` is false for a list of file names only).
    Search { files: Vec<(String, usize)>, matches: usize, counts: bool },
    /// Nothing found.
    Nothing,
    /// A list of paths or names: the entries, and for a Glob the folders they sit in with how many each.
    Listing { names: Vec<String>, folders: Vec<(String, usize)> },
    /// A file read: the lines it showed, whether that is the whole file, and its first lines.
    Read { from: u64, to: u64, whole: bool, head: Vec<String> },
    /// An edit or a write: the lines it changed, and whether it made a new file (a write only).
    Changed { added: usize, removed: usize, created: bool },
    /// Tests: the counts the runner printed, the tests that failed, and Claude Code's exit code when it failed.
    Tests { passed: usize, failed: usize, ignored: usize, names: Vec<String>, parsed: bool, exit: Option<i32> },
    /// A build: how many warnings and errors it printed and the first of them.
    Build { warnings: usize, errors: usize, first: Option<String>, exit: Option<i32> },
    /// A script or a command: its exit code and how many lines it printed.
    Ran { exit: i32, lines: usize },
    /// A commit: its short hash, its message, its branch and the lines it changed.
    Commit { hash: String, message: String, branch: String, files: usize, added: usize, removed: usize },
    /// A push: why it was rejected, when it was.
    Pushed { rejected: Option<String> },
    /// `git status`: the branch and each changed file with its letter.
    Status { branch: String, files: Vec<(char, String)> },
    /// `git diff`: files and lines.
    Diff { files: usize, added: usize, removed: usize },
    /// `git log`: how many commits.
    Log { commits: usize },
    /// A web search with this many results, when the answer says.
    Results(Option<usize>),
    /// A call that ended well and has nothing the plugin can read out of it.
    Done,
    /// A call that failed: the first line of what it said.
    Failed(String),
}

/// A call, classified: its kind, its words and its parsed result.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub kind: Kind,
    /// The Live card's title: "Search", "Tests", "Commit".
    pub name: String,
    /// The chat row's verb: "Searched", "Ran tests", "Committed".
    pub past: String,
    /// What it touched: a pattern, a path, a command, an address.
    pub target: String,
    /// The first word of a git command (`commit`, `push`), else empty.
    pub sub: String,
    pub outcome: Outcome,
}

impl Look {
    /// Whether its target is code (a path, a pattern, a command, an address), set in mono: a web search's words and a commit's
    /// message are prose.
    pub fn code_target(&self) -> bool {
        self.kind != Kind::Web && !matches!(self.outcome, Outcome::Commit { .. })
    }

    pub fn icon(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Search | Kind::Find => &icons::SEARCH,
            Kind::Read => &FILE_TEXT,
            Kind::Edit => &icons::PENCIL,
            Kind::Write => &FILE_PLUS,
            Kind::Tests => &FLASK,
            Kind::Build => &WRENCH,
            Kind::Script | Kind::Command => &TERMINAL,
            Kind::List => &FOLDER,
            Kind::Git => &GIT_BRANCH,
            Kind::Fetch | Kind::Web => &GLOBE,
            Kind::Browser => &POINTER,
            Kind::Mcp | Kind::Other => &PLUG,
        }
    }

    /// Whether the call failed or found nothing wrong to say about: only a failed call says `Failed`, or a push that was
    /// rejected, or tests that did not all pass.
    pub fn bad(&self) -> bool {
        match &self.outcome {
            Outcome::Failed(_) => true,
            Outcome::Pushed { rejected } => rejected.is_some(),
            Outcome::Tests { failed, exit, .. } => *failed > 0 || exit.is_some_and(|code| code != 0),
            Outcome::Build { errors, exit, .. } => *errors > 0 || exit.is_some_and(|code| code != 0),
            Outcome::Ran { exit, .. } => *exit != 0,
            _ => false,
        }
    }
}

/// The words of a shell command, split at spaces, with quotes kept together and taken off.
fn words(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let (mut word, mut quote, mut any) = (String::new(), None::<char>, false);
    for ch in command.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => {
                quote = Some(ch);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    out.push(std::mem::take(&mut word));
                    any = false;
                }
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        out.push(word);
    }
    out
}

/// The command a call runs, with what comes before it taken off: `cd dir &&`, environment assignments, `time`, and Wings'
/// build queue (`sh scripts/build.sh`). Only its first part, up to `&&`, `;` or a pipe.
pub fn bare_command(command: &str) -> String {
    let mut rest = command.trim();
    loop {
        // `cd x && ...`, `cd x; ...`
        let words_of = words(rest.lines().next().unwrap_or_default());
        if words_of.first().map(String::as_str) == Some("cd")
            && let Some(at) = rest.find("&&").map(|at| (at, 2)).or_else(|| rest.find(';').map(|at| (at, 1)))
        {
            rest = rest[at.0 + at.1..].trim_start();
            continue;
        }
        break;
    }
    let mut parts = words(rest.lines().next().unwrap_or_default());
    // Environment assignments, `time`, `sudo`, `rtk`.
    while parts.first().is_some_and(|word| (word.contains('=') && !word.starts_with('-') && !word.contains('/') ) || matches!(word.as_str(), "time" | "sudo" | "rtk" | "command" | "exec")) {
        parts.remove(0);
    }
    // `sh scripts/build.sh <command>`: the command is what runs.
    if matches!(parts.first().map(String::as_str), Some("sh" | "bash")) && parts.get(1).is_some_and(|script| script.ends_with("build.sh")) {
        parts.drain(..2);
    }
    let mut kept: Vec<String> = Vec::new();
    for part in parts {
        if matches!(part.as_str(), "&&" | ";" | "|" | "||" | "2>&1" | ">" | ">>") {
            break;
        }
        kept.push(part);
    }
    kept.join(" ")
}

/// Which kind a shell command is, by its first program, and the target it names.
fn classify_command(command: &str) -> (Kind, String, String) {
    let bare = bare_command(command);
    let parts = words(&bare);
    let program = parts.first().map(|word| word.rsplit('/').next().unwrap_or(word).to_owned()).unwrap_or_default();
    let args: Vec<&str> = parts.iter().skip(1).map(String::as_str).collect();
    let second = args.iter().find(|arg| !arg.starts_with('-')).copied().unwrap_or_default();
    let has = |names: &[&str]| args.iter().any(|arg| names.contains(arg));
    let package_manager = matches!(program.as_str(), "pnpm" | "npm" | "yarn" | "bun" | "npx" | "pnpx");
    let test_script = |arg: &str| arg == "test" || arg.starts_with("test:") || matches!(arg, "vitest" | "jest" | "playwright" | "mocha");
    // `cat > file <<EOF` writes the file (`>>` adds to it): before this it read as a Read of nothing.
    if program == "cat"
        && let Some((path, append)) = written_by_cat(command)
    {
        return (if append { Kind::Edit } else { Kind::Write }, path, String::new());
    }
    let kind_and_target = match program.as_str() {
        "rg" | "grep" | "egrep" | "fgrep" | "ag" | "ack" => (Kind::Search, search_pattern(&args)),
        "find" | "fd" => (Kind::Find, args.iter().find(|arg| !arg.starts_with('-')).map_or_else(|| ".".to_owned(), |arg| (*arg).to_owned())),
        "sed" if args.iter().any(|arg| arg.starts_with("-i") || *arg == "--in-place") => (Kind::Edit, args.last().map(|arg| (*arg).to_owned()).unwrap_or_default()),
        "sed" if has(&["-n"]) => (Kind::Read, args.last().map(|arg| (*arg).to_owned()).unwrap_or_default()),
        "cat" | "bat" => (Kind::Read, args.last().map(|arg| (*arg).to_owned()).unwrap_or_default()),
        "head" | "tail" if !args.is_empty() => (Kind::Read, args.last().map(|arg| (*arg).to_owned()).unwrap_or_default()),
        "ls" | "tree" | "exa" | "eza" => (Kind::List, args.iter().rev().find(|arg| !arg.starts_with('-')).map_or_else(|| ".".to_owned(), |arg| (*arg).to_owned())),
        "git" => {
            let mut skip = false;
            let sub = args
                .iter()
                .find(|arg| {
                    if skip {
                        skip = false;
                        return false;
                    }
                    if matches!(**arg, "-C" | "-c" | "--git-dir" | "--work-tree") {
                        skip = true;
                        return false;
                    }
                    !arg.starts_with('-')
                })
                .copied()
                .unwrap_or_default();
            return (Kind::Git, sub.to_owned(), bare.clone());
        }
        "cargo" if matches!(second, "test" | "nextest" | "t") => (Kind::Tests, bare.clone()),
        "cargo" if matches!(second, "build" | "check" | "clippy" | "b" | "c" | "doc" | "bench") => (Kind::Build, bare.clone()),
        "go" if second == "test" => (Kind::Tests, bare.clone()),
        "vitest" | "jest" | "pytest" | "mocha" | "playwright" => (Kind::Tests, bare.clone()),
        _ if package_manager && args.iter().any(|arg| test_script(arg)) => (Kind::Tests, bare.clone()),
        "tsc" | "make" | "vite" | "webpack" | "esbuild" | "rollup" | "turbo" => (Kind::Build, bare.clone()),
        _ if package_manager && args.iter().any(|arg| matches!(*arg, "build" | "tsc" | "typecheck" | "lint") || arg.starts_with("build:")) => (Kind::Build, bare.clone()),
        _ if parts.get(1).is_some_and(|script| script.ends_with("build-rust.sh") || script.ends_with("build.sh")) && matches!(program.as_str(), "sh" | "bash") => (Kind::Build, bare.clone()),
        "python" | "python3" | "node" | "ruby" | "perl" | "deno" | "tsx" | "ts-node" | "php" => {
            let inline = args.is_empty() || has(&["-c", "-e", "-", "-p"]) || command.contains("<<");
            (Kind::Script, if inline { format!("{program} · inline") } else { format!("{program} {}", second) })
        }
        _ => (Kind::Command, bare.clone()),
    };
    (kind_and_target.0, kind_and_target.1, String::new())
}

/// The file `cat`'s output is sent to on the command's first line, and whether it is added to (`>>`), up to a pipe or
/// the next command.
fn written_by_cat(command: &str) -> Option<(String, bool)> {
    let parts = words(command.lines().next().unwrap_or_default());
    let start = parts.iter().position(|word| word == "cat")?;
    let mut rest = parts[start + 1..].iter().take_while(|word| !matches!(word.as_str(), "|" | "||" | "&&" | ";"));
    while let Some(word) = rest.next() {
        let (append, path) = match word.as_str() {
            ">" => (false, rest.next()?.clone()),
            ">>" => (true, rest.next()?.clone()),
            _ if word.starts_with(">>") => (true, word[2..].to_owned()),
            _ if word.starts_with('>') && !word.starts_with(">&") => (false, word[1..].to_owned()),
            _ => continue,
        };
        return Some((path, append));
    }
    None
}

/// The pattern a `rg` or `grep` command searches for: its first argument that is not a flag or a flag's value.
fn search_pattern(args: &[&str]) -> String {
    let takes_value = ["-g", "--glob", "-t", "--type", "-A", "-B", "-C", "-m", "--max-count", "-e", "--regexp", "-f", "--file", "-M", "--max-columns", "--include", "--exclude"];
    let mut skip = false;
    for (at, arg) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if takes_value.contains(arg) {
            // `-e pattern` is the pattern itself.
            if matches!(*arg, "-e" | "--regexp") {
                return args.get(at + 1).map(|pattern| (*pattern).to_owned()).unwrap_or_default();
            }
            skip = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        return (*arg).to_owned();
    }
    String::new()
}

/// The path or glob scope of a `rg` command (the argument after its pattern), and its `-g` globs.
pub fn search_scope(command: &str) -> Vec<String> {
    let bare = bare_command(command);
    let parts = words(&bare);
    let args: Vec<&str> = parts.iter().skip(1).map(String::as_str).collect();
    let pattern = search_pattern(&args);
    let mut found = Vec::new();
    let mut skip = false;
    let mut seen_pattern = false;
    for (at, arg) in args.iter().enumerate() {
        if skip {
            skip = false;
            continue;
        }
        if matches!(*arg, "-g" | "--glob" | "--include" | "-t" | "--type") {
            if let Some(next) = args.get(at + 1) {
                found.push((*next).to_owned());
            }
            skip = true;
            continue;
        }
        if matches!(*arg, "-A" | "-B" | "-C" | "-m" | "--max-count" | "-M" | "--max-columns" | "-f" | "--file" | "--exclude") {
            skip = true;
            continue;
        }
        if arg.starts_with('-') {
            continue;
        }
        if !seen_pattern && *arg == pattern {
            seen_pattern = true;
            continue;
        }
        found.push((*arg).to_owned());
    }
    found
}

/// A tool call as the chat draws it, or None for a call drawn some other way (helpers, the checklist, skills...).
pub fn look(tool: &Tool, cwd: &str) -> Option<Look> {
    let name = tool.name.as_str();
    if DRAWN_ELSEWHERE.contains(&name) || matches!(tool.detail, Detail::Findings(_) | Detail::Shared(_) | Detail::Browsed(_) | Detail::Peer(_)) {
        return None;
    }
    let short = |path: &str| crate::edits::relative(cwd, path).to_owned();
    let mut sub = String::new();
    let (kind, target) = match name {
        "Grep" => (Kind::Search, tool.summary.clone()),
        "Glob" => (Kind::Find, tool.summary.clone()),
        "Read" => (Kind::Read, short(&tool.summary)),
        "Edit" | "MultiEdit" | "NotebookEdit" => (Kind::Edit, short(&tool.summary)),
        "Write" => (Kind::Write, short(&tool.summary)),
        "WebFetch" => (Kind::Fetch, tool.summary.clone()),
        "WebSearch" => (Kind::Web, tool.summary.clone()),
        "Bash" => {
            let command = match &tool.detail {
                Detail::Command(command) => command.as_str(),
                _ => tool.summary.as_str(),
            };
            let (kind, target, git) = classify_command(command);
            if kind == Kind::Git {
                sub = target;
                (kind, git)
            } else {
                (kind, target)
            }
        }
        _ if name.starts_with("mcp__") => {
            let (_, action, _) = mcp_parts(name);
            if is_browser(name) { (Kind::Browser, tool.summary.clone()) } else { (Kind::Mcp, format!("{action} {}", tool.summary).trim().to_owned()) }
        }
        _ => (Kind::Other, tool.summary.clone()),
    };
    let (title, past) = words_for(kind, &sub, name);
    let target = match kind {
        Kind::Git => git_target(&sub, &target),
        Kind::Fetch => domain_and_path(&target).0,
        _ => target,
    };
    let mut look = Look { kind, name: title, past, target, sub, outcome: Outcome::Pending };
    look.outcome = outcome(&look, tool);
    // Reading an issue or listing them says what it read.
    if let Some((past, target)) = crate::issue_call::quiet_words(tool) {
        look.past = past.to_owned();
        look.target = target;
    }
    // A git commit's row names the commit itself once it has a result.
    if let Outcome::Commit { hash, message, .. } = &look.outcome {
        look.target = format!("{hash} {message}");
    }
    Some(look)
}

/// `mcp__server__tool` as (the name to show, the action, the server).
fn mcp_parts(name: &str) -> (String, String, String) {
    let rest = name.strip_prefix("mcp__").unwrap_or(name);
    let parts: Vec<&str> = rest.split("__").collect();
    let server = parts.first().copied().unwrap_or_default();
    let action = parts.last().copied().filter(|_| parts.len() > 1).unwrap_or_default();
    // Wings' own tools are `mcp__wings__<plugin>__<tool>`: the plugin is the name.
    let shown = if matches!(server, "wings") && parts.len() > 2 { parts[1] } else { server };
    (shown.to_owned(), action.to_owned(), server.to_owned())
}

/// Claude's browser and computer use tools: Wings' browser, a browse or Chrome DevTools server (a plugin's too), and computer use.
fn is_browser(name: &str) -> bool {
    let (_, _, server) = mcp_parts(name);
    name.contains("__browser__")
        || name.contains("__browse__")
        || server.ends_with("_browse")
        || server.ends_with("chrome-devtools")
        || name.contains("computer-use")
        || name.contains("__computer__")
}

/// The card's title and the row's verb for a kind.
fn words_for(kind: Kind, sub: &str, name: &str) -> (String, String) {
    let two = |a: &str, b: &str| (a.to_owned(), b.to_owned());
    match kind {
        Kind::Search => two("Search", "Searched"),
        Kind::Find => two("Find files", "Found files"),
        Kind::Read => two("Read", "Read"),
        Kind::Edit => two("Edit", "Edited"),
        Kind::Write => two("Write", "Wrote"),
        Kind::Tests => two("Tests", "Ran tests"),
        Kind::Build => two("Build", "Built"),
        Kind::Script => two("Script", "Ran a script"),
        Kind::Command => two("Command", "Ran"),
        Kind::List => two("List", "Listed"),
        Kind::Git => match sub {
            "commit" => two("Commit", "Committed"),
            "push" => two("Push", "Pushed"),
            "status" => two("Git status", "Checked status"),
            "diff" => two("Git diff", "Diffed"),
            "log" => two("Git log", "Read the log"),
            "pull" | "fetch" => two("Pull", "Pulled"),
            "add" => two("Stage", "Staged"),
            "checkout" | "switch" => two("Switch", "Switched"),
            _ => two("Git", "Ran git"),
        },
        Kind::Fetch => two("Fetch", "Read a page"),
        Kind::Web => two("Search", "Searched the web"),
        Kind::Browser => {
            let (_, action, _) = mcp_parts(name);
            match action.as_str() {
                "open" | "navigate" | "navigate_page" | "new_page" => two("Navigate", "Opened"),
                "click" => two("Click", "Clicked"),
                "fill" | "type" => two("Type", "Typed in"),
                "press" | "press_key" => two("Press", "Pressed"),
                "snapshot" | "take_snapshot" => two("Snapshot", "Read the page"),
                "screenshot" | "take_screenshot" => two("Screenshot", "Took a screenshot"),
                "scroll" => two("Scroll", "Scrolled"),
                "hover" => two("Hover", "Hovered"),
                "select" => two("Select", "Chose"),
                "wait_for" => two("Wait", "Waited for"),
                "eval" | "evaluate_script" => two("Run script", "Ran a script in the page"),
                _ => (capital(&action.replace('_', " ")), format!("Used {}", action.replace('_', " "))),
            }
        }
        Kind::Mcp => {
            let (shown, _, _) = mcp_parts(name);
            two(&shown, &shown)
        }
        Kind::Other => (name.to_owned(), name.to_owned()),
    }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}

/// A git command's target: the branch and remote a push names, else the command itself.
fn git_target(sub: &str, command: &str) -> String {
    let parts = words(command);
    let rest: Vec<&str> = parts.iter().skip(1).map(String::as_str).skip_while(|arg| *arg != sub).skip(1).filter(|arg| !arg.starts_with('-')).collect();
    match sub {
        "push" | "pull" | "fetch" => rest.join(" "),
        "commit" | "status" | "diff" | "log" | "add" | "checkout" | "switch" => rest.join(" "),
        _ => command.to_owned(),
    }
}

/// An address as its domain and its path.
pub fn domain_and_path(url: &str) -> (String, String) {
    let bare = url.split_once("://").map_or(url, |(_, rest)| rest);
    let (domain, path) = bare.split_once('/').map_or((bare, ""), |(domain, path)| (domain, path));
    let path = path.split(['?', '#']).next().unwrap_or_default();
    (domain.trim_start_matches("www.").to_owned(), if path.is_empty() { String::new() } else { format!("/{path}") })
}

/// The first line of what a failed call said, for a summary.
fn first_line(output: &str) -> String {
    let lines = output.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("Exit code"));
    lines.into_iter().next().map(|line| truncate(line, 80)).unwrap_or_default()
}

/// What `tool`'s result says, by the kind `look` found.
fn outcome(look: &Look, tool: &Tool) -> Outcome {
    let Some((output, failed)) = tool.output.as_ref().map(|(output, failed)| (output.as_str(), *failed)) else {
        return Outcome::Pending;
    };
    let exit = exit_code(output);
    let body: String = if exit.is_some() { output.lines().skip(1).collect::<Vec<_>>().join("\n") } else { output.to_owned() };
    match look.kind {
        Kind::Search => {
            // `rg` and `grep` print nothing and exit 1 when they find nothing; any other failure is an error.
            if body.trim().is_empty() && (!failed || exit == Some(1)) {
                return Outcome::Nothing;
            }
            if failed {
                let line = first_line(&body);
                return Outcome::Failed(if line.is_empty() { format!("exit {}", exit.unwrap_or(1)) } else { line });
            }
            parse_search(&body)
        }
        Kind::Find | Kind::List => {
            if failed {
                return Outcome::Failed(first_line(&body));
            }
            if body.trim().is_empty() || body.trim_start().starts_with("No files found") {
                return Outcome::Nothing;
            }
            parse_listing(&body, look.kind == Kind::Find)
        }
        Kind::Read => {
            if failed {
                return Outcome::Failed(first_line(&body));
            }
            parse_read(tool, &body)
        }
        Kind::Edit => {
            if failed {
                return Outcome::Failed(first_line(&body));
            }
            match &tool.detail {
                Detail::Diff(diff) => Outcome::Changed { added: diff.added, removed: diff.removed, created: false },
                _ => Outcome::Done,
            }
        }
        Kind::Write => {
            if failed {
                return Outcome::Failed(first_line(&body));
            }
            match &tool.detail {
                Detail::Write { lines, .. } => Outcome::Changed { added: *lines, removed: 0, created: output.contains("created") },
                _ => Outcome::Done,
            }
        }
        Kind::Tests => parse_tests(&body, exit, failed),
        Kind::Build => parse_build(&body, exit, failed),
        Kind::Script | Kind::Command => {
            let lines = body.lines().filter(|line| !line.trim().is_empty()).count();
            match (exit, failed) {
                (Some(code), _) if code != 0 => Outcome::Ran { exit: code, lines },
                (None, true) => Outcome::Failed(first_line(&body)),
                _ => Outcome::Ran { exit: 0, lines },
            }
        }
        Kind::Git => parse_git(&look.sub, &body, exit, failed),
        Kind::Fetch => {
            if failed {
                Outcome::Failed(first_line(&body))
            } else {
                Outcome::Done
            }
        }
        Kind::Web => {
            if failed {
                return Outcome::Failed(first_line(&body));
            }
            let urls = body.matches("\"url\"").count();
            Outcome::Results((urls > 0).then_some(urls))
        }
        Kind::Browser | Kind::Mcp | Kind::Other => {
            if failed {
                Outcome::Failed(first_line(&body))
            } else {
                Outcome::Done
            }
        }
    }
}

/// `path:line:text` lines, `path:count` lines, or a list of paths.
fn parse_search(body: &str) -> Outcome {
    let mut files: Vec<(String, usize)> = Vec::new();
    let mut counts = false;
    let bump = |path: &str, by: usize, files: &mut Vec<(String, usize)>| match files.iter_mut().find(|(seen, _)| seen == path) {
        Some((_, n)) => *n += by,
        None => files.push((path.to_owned(), by)),
    };
    for line in body.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() || line.starts_with("Found ") || line.starts_with("No ") || line == "--" {
            continue;
        }
        if let Some((path, rest)) = line.split_once(':').filter(|(path, _)| !path.is_empty() && !path.contains(char::is_whitespace)) {
            let digits = rest.chars().take_while(char::is_ascii_digit).count();
            let tail = &rest[digits..];
            if digits > 0 && tail.is_empty() {
                // `path:count`
                counts = true;
                bump(path, rest.parse().unwrap_or(1), &mut files);
                continue;
            }
            if digits > 0 && (tail.starts_with(':') || tail.starts_with('-')) {
                counts = true;
                bump(path, 1, &mut files);
                continue;
            }
        }
        // A list of paths.
        if !line.contains(char::is_whitespace) || line.starts_with('/') {
            bump(line.trim(), 1, &mut files);
        }
    }
    if files.is_empty() {
        return Outcome::Nothing;
    }
    // Most matches first; equal counts keep their order.
    files.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    let matches = if counts { files.iter().map(|(_, n)| n).sum() } else { 0 };
    Outcome::Search { files, matches, counts }
}

/// One entry a line, for `ls` and `Glob`.
fn parse_listing(body: &str, find: bool) -> Outcome {
    let mut names: Vec<String> = body.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with("total ")).map(str::to_owned).collect();
    if names.len() == 1 && names[0].contains(char::is_whitespace) && !find {
        names = names[0].split_whitespace().map(str::to_owned).collect();
    }
    // `ls -l` lines end in the name.
    let long = names.iter().all(|name| name.split_whitespace().count() >= 8);
    if long && !names.is_empty() {
        names = names.iter().map(|name| name.split_whitespace().last().unwrap_or_default().to_owned()).collect();
    }
    let mut folders: Vec<(String, usize)> = Vec::new();
    if find {
        for name in &names {
            let folder = name.rsplit_once('/').map_or(String::new(), |(folder, _)| format!("{folder}/"));
            match folders.iter_mut().find(|(seen, _)| *seen == folder) {
                Some((_, n)) => *n += 1,
                None => folders.push((folder, 1)),
            }
        }
        folders.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    }
    Outcome::Listing { names, folders }
}

/// The lines a read showed: from the numbers Claude Code prints before each line, else from the call's own range.
fn parse_read(tool: &Tool, body: &str) -> Outcome {
    let numbered = |line: &str| -> Option<(u64, String)> {
        let trimmed = line.trim_start();
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        let rest = &trimmed[digits..];
        let text = rest.strip_prefix('→').or_else(|| rest.strip_prefix('\t'))?;
        (digits > 0).then(|| (trimmed[..digits].parse().unwrap_or(0), text.to_owned()))
    };
    let lines: Vec<(u64, String)> = body.lines().filter_map(numbered).collect();
    let cut = body.ends_with('…');
    let range = match &tool.detail {
        Detail::Read(Some(range)) => parse_range(range),
        _ => None,
    };
    if body.trim().is_empty() && !tool.images.is_empty() {
        return Outcome::Done;
    }
    if let Some(((first, _), (last, _))) = lines.first().zip(lines.last()) {
        let to = match range {
            Some((_, Some(end))) if cut => end,
            _ => *last,
        };
        let from = range.map_or(*first, |(start, _)| start).max(*first).min(*first);
        // A read that gave no offset or limit shows the file from its start to the default limit: the whole file when the
        // text was not cut and ended before that limit.
        let whole = range.is_none() && !cut && *first == 1 && *last < 2000;
        return Outcome::Read { from, to, whole, head: lines.iter().take(3).map(|(_, text)| text.clone()).collect() };
    }
    // A `sed -n 'a,bp'` or `cat` through Bash: no numbers, the lines as they are.
    let plain: Vec<&str> = body.lines().collect();
    let (from, to) = match &tool.detail {
        Detail::Command(command) => sed_range(command).unwrap_or((1, plain.len() as u64)),
        _ => (1, plain.len() as u64),
    };
    if plain.is_empty() {
        return Outcome::Done;
    }
    Outcome::Read { from, to: if cut { to } else { from + plain.len() as u64 - 1 }, whole: false, head: plain.iter().take(3).map(|line| (*line).to_owned()).collect() }
}

/// "lines 40–118" or "from line 40", as `Detail::Read` writes them: the first line and the last when the call said it.
fn parse_range(range: &str) -> Option<(u64, Option<u64>)> {
    if let Some(start) = range.strip_prefix("from line ") {
        return Some((start.trim().parse().ok()?, None));
    }
    let rest = range.strip_prefix("lines ")?;
    let (a, b) = rest.split_once('–').or_else(|| rest.split_once('-'))?;
    Some((a.trim().parse().ok()?, Some(b.trim().parse().ok()?)))
}

/// `sed -n '40,118p' file`: its two numbers.
fn sed_range(command: &str) -> Option<(u64, u64)> {
    let bare = bare_command(command);
    let parts = words(&bare);
    let script = parts.iter().skip(1).find(|part| part.ends_with('p') && part.chars().next().is_some_and(|c| c.is_ascii_digit()))?;
    let (a, b) = script.trim_end_matches('p').split_once(',')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn numbers_in(line: &str, word: &str) -> Option<usize> {
    let tokens: Vec<&str> = line.split(|c: char| !c.is_alphanumeric()).filter(|token| !token.is_empty()).collect();
    tokens.windows(2).find(|pair| pair[1] == word && pair[0].chars().all(|c| c.is_ascii_digit())).and_then(|pair| pair[0].parse().ok())
}

/// A test runner's counts: cargo's `test result:` lines, vitest's `Tests  2 failed | 38 passed (40)`, jest's `Tests: ...` and
/// pytest's last line.
fn parse_tests(body: &str, exit: Option<i32>, failed_call: bool) -> Outcome {
    let (mut passed, mut failed, mut ignored, mut parsed) = (0, 0, 0, false);
    let mut names: Vec<String> = Vec::new();
    let mut js_total = false;
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("test result:") {
            parsed = true;
            passed += numbers_in(rest, "passed").unwrap_or(0);
            failed += numbers_in(rest, "failed").unwrap_or(0);
            ignored += numbers_in(rest, "ignored").unwrap_or(0);
        } else if trimmed.starts_with("Tests") && !trimmed.starts_with("Tests:") && trimmed[5..].starts_with(char::is_whitespace) && !js_total {
            // vitest
            parsed = true;
            js_total = true;
            passed = numbers_in(trimmed, "passed").unwrap_or(0);
            failed = numbers_in(trimmed, "failed").unwrap_or(0);
            ignored = numbers_in(trimmed, "skipped").unwrap_or(0) + numbers_in(trimmed, "todo").unwrap_or(0);
        } else if let Some(rest) = trimmed.strip_prefix("Tests:") {
            // jest
            parsed = true;
            js_total = true;
            passed = numbers_in(rest, "passed").unwrap_or(0);
            failed = numbers_in(rest, "failed").unwrap_or(0);
            ignored = numbers_in(rest, "skipped").unwrap_or(0) + numbers_in(rest, "todo").unwrap_or(0);
        } else if trimmed.contains(" passed") && trimmed.contains(" in ") && (trimmed.starts_with('=') || trimmed.ends_with('=')) {
            // pytest
            parsed = true;
            passed = numbers_in(trimmed, "passed").unwrap_or(0);
            failed = numbers_in(trimmed, "failed").unwrap_or(0);
            ignored = numbers_in(trimmed, "skipped").unwrap_or(0);
        }
        if let Some(name) = trimmed.strip_prefix("test ").and_then(|rest| rest.strip_suffix(" ... FAILED")) {
            names.push(name.trim().to_owned());
        } else if let Some(name) = trimmed.strip_prefix("FAIL ").filter(|name| !name.trim().is_empty()) {
            names.push(name.trim().to_owned());
        } else if let Some(name) = trimmed.strip_prefix("FAILED ").filter(|name| !name.trim().is_empty()) {
            names.push(truncate(name.split(" - ").next().unwrap_or(name).trim(), 80));
        }
    }
    names.dedup();
    names.truncate(4);
    let exit = exit.or(failed_call.then_some(1));
    Outcome::Tests { passed, failed, ignored, names, parsed, exit }
}

/// A build's warnings, errors and the first warning, from `warning:` and `error` lines, with the place after `-->`.
fn parse_build(body: &str, exit: Option<i32>, failed_call: bool) -> Outcome {
    let (mut warnings, mut summed, mut errors) = (0, 0, 0);
    let mut first: Option<String> = None;
    let lines: Vec<&str> = body.lines().collect();
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("warning:") {
            if trimmed.contains(" generated ") {
                summed += numbers_in(trimmed.split(" generated ").nth(1).unwrap_or_default(), "warnings").or_else(|| numbers_in(trimmed.split(" generated ").nth(1).unwrap_or_default(), "warning")).unwrap_or(0);
                continue;
            }
            warnings += 1;
            if first.is_none() {
                let place = lines.get(at + 1).map(|next| next.trim()).filter(|next| next.starts_with("-->")).unwrap_or_default();
                first = Some(if place.is_empty() { trimmed.to_owned() } else { format!("{trimmed}\n{place}") });
            }
        } else if (trimmed.starts_with("error[") || trimmed.starts_with("error:") && !trimmed.contains("could not compile") && !trimmed.contains("aborting due")) || trimmed.contains(" error TS") {
            errors += 1;
            if first.is_none() {
                first = Some(trimmed.to_owned());
            }
        }
    }
    let warnings = if summed > 0 { summed } else { warnings };
    let exit = exit.or(failed_call.then_some(1));
    Outcome::Build { warnings, errors, first, exit }
}

fn parse_git(sub: &str, body: &str, exit: Option<i32>, failed_call: bool) -> Outcome {
    let failed = failed_call || exit.is_some_and(|code| code != 0);
    match sub {
        "commit" => {
            if let Some(line) = body.lines().find(|line| line.starts_with('[')) {
                let (head, message) = line[1..].split_once(']').unwrap_or((line, ""));
                let mut parts = head.split_whitespace();
                let branch = parts.next().unwrap_or_default().to_owned();
                let hash = head.split_whitespace().last().filter(|hash| *hash != branch).unwrap_or_default().trim_matches(['(', ')']).to_owned();
                let stat = body.lines().find(|line| line.contains("changed")).unwrap_or_default();
                return Outcome::Commit {
                    hash,
                    message: message.trim().to_owned(),
                    branch,
                    files: numbers_in(stat, "files").or_else(|| numbers_in(stat, "file")).unwrap_or(0),
                    added: numbers_in(stat, "insertions").or_else(|| numbers_in(stat, "insertion")).unwrap_or(0),
                    removed: numbers_in(stat, "deletions").or_else(|| numbers_in(stat, "deletion")).unwrap_or(0),
                };
            }
            let line = first_line(body);
            if failed { Outcome::Failed(if line.is_empty() { "nothing committed".to_owned() } else { line }) } else { Outcome::Done }
        }
        "push" => {
            let rejected = body.lines().find(|line| line.contains("[rejected]") || line.contains("[remote rejected]")).map(|line| {
                let reason = line.rsplit_once('(').map(|(_, reason)| reason.trim_end_matches(')').trim().to_owned());
                reason.filter(|reason| !reason.is_empty()).unwrap_or_else(|| "rejected".to_owned())
            });
            match (rejected, failed) {
                (Some(reason), _) => Outcome::Pushed { rejected: Some(reason) },
                (None, true) => Outcome::Failed(body.lines().find(|line| line.starts_with("error:") || line.starts_with("fatal:")).map_or_else(|| first_line(body), |line| truncate(line, 80))),
                (None, false) => Outcome::Pushed { rejected: None },
            }
        }
        "status" => {
            if failed {
                return Outcome::Failed(first_line(body));
            }
            let mut branch = String::new();
            let mut files: Vec<(char, String)> = Vec::new();
            let mut untracked = false;
            for line in body.lines() {
                if let Some(rest) = line.strip_prefix("## ") {
                    branch = rest.split("...").next().unwrap_or(rest).to_owned();
                } else if let Some(rest) = line.strip_prefix("On branch ") {
                    branch = rest.trim().to_owned();
                } else if line.starts_with("Untracked files") {
                    untracked = true;
                } else if let Some(entry) = line.strip_prefix('\t') {
                    let entry = entry.trim();
                    let letter_and_path = [("modified:", 'M'), ("new file:", 'A'), ("deleted:", 'D'), ("renamed:", 'R')].iter().find_map(|(label, letter)| entry.strip_prefix(label).map(|path| (*letter, path.trim().to_owned())));
                    match letter_and_path {
                        Some(found) => files.push(found),
                        None if untracked && !entry.is_empty() => files.push(('?', entry.to_owned())),
                        None => {}
                    }
                } else if let (Some(code), Some(path)) = (line.get(..2), line.get(3..))
                    && line.as_bytes()[2] == b' '
                    && !path.trim().is_empty()
                    && (!line.starts_with(' ') || code == " M" || code == " D")
                {
                    // `git status --short`: two letters, a space and the path.
                    files.push((code.trim().chars().next().unwrap_or('M'), path.trim().to_owned()));
                }
            }
            Outcome::Status { branch, files }
        }
        "diff" | "show" => {
            if failed {
                return Outcome::Failed(first_line(body));
            }
            let files = body.lines().filter(|line| line.starts_with("diff --git")).count();
            let added = body.lines().filter(|line| line.starts_with('+') && !line.starts_with("+++")).count();
            let removed = body.lines().filter(|line| line.starts_with('-') && !line.starts_with("---")).count();
            if files == 0 && body.trim().is_empty() {
                return Outcome::Nothing;
            }
            Outcome::Diff { files, added, removed }
        }
        "log" => {
            if failed {
                return Outcome::Failed(first_line(body));
            }
            let full = body.lines().filter(|line| line.starts_with("commit ")).count();
            let commits = if full > 0 { full } else { body.lines().filter(|line| !line.trim().is_empty()).count() };
            Outcome::Log { commits }
        }
        _ if failed => Outcome::Failed(first_line(body)),
        _ => Outcome::Done,
    }
}

/// What a call's row says after its target, and the tone it is said in: "muted", "danger", "warn" or "success".
pub fn said(look: &Look) -> (String, &'static str) {
    let n = |count: usize, word: &str| plural(count, word);
    match &look.outcome {
        Outcome::Pending => (String::new(), "muted"),
        Outcome::Search { files, matches, counts } => {
            if *counts {
                (format!("{} in {}", n(*matches, "match").replace("matchs", "matches"), n(files.len(), "file")), "muted")
            } else {
                (n(files.len(), "file"), "muted")
            }
        }
        Outcome::Nothing => ("No matches".to_owned(), "muted"),
        Outcome::Listing { names, folders } => {
            if look.kind == Kind::Find {
                (format!("{} in {}", n(names.len(), "file"), n(folders.len(), "folder")), "muted")
            } else {
                (n(names.len(), "entry").replace("entrys", "entries"), "muted")
            }
        }
        Outcome::Read { from, to, whole, .. } => {
            if *whole {
                (format!("whole file · {}", n((*to).max(1) as usize, "line")), "muted")
            } else {
                (format!("lines {from} to {to}"), "muted")
            }
        }
        Outcome::Changed { added, removed, created } => {
            if look.kind == Kind::Write {
                (format!("+{added}{}", if *created { " new file" } else { "" }), "success")
            } else {
                (format!("+{added} −{removed}"), "success")
            }
        }
        Outcome::Tests { passed, failed, parsed, exit, .. } => match (*parsed, *failed, exit) {
            (true, 0, Some(code)) if *code != 0 => (format!("{passed} passed · exit {code}"), "danger"),
            (true, 0, _) => (format!("{passed} passed"), "muted"),
            (true, failed, _) => (format!("{passed} passed, {failed} failed"), "danger"),
            (false, _, Some(code)) if *code != 0 => (format!("failed · exit {code}"), "danger"),
            _ => ("done".to_owned(), "muted"),
        },
        Outcome::Build { warnings, errors, exit, .. } => match (*errors, *warnings, exit) {
            (errors, _, _) if errors > 0 => (n(errors, "error"), "danger"),
            (_, _, Some(code)) if *code != 0 => (format!("failed · exit {code}"), "danger"),
            (_, 0, _) => ("Built".to_owned(), "muted"),
            (_, warnings, _) => (n(warnings, "warning"), "warn"),
        },
        Outcome::Ran { exit, lines } => {
            if *exit != 0 {
                (format!("exit {exit}"), "danger")
            } else if *lines == 0 {
                ("exit 0".to_owned(), "muted")
            } else {
                (format!("exit 0 · {} of output", n(*lines, "line")), "muted")
            }
        }
        Outcome::Commit { files, added, removed, .. } => {
            if *files > 0 {
                (format!("+{added} −{removed} · {}", n(*files, "file")), "success")
            } else {
                ("committed".to_owned(), "muted")
            }
        }
        Outcome::Pushed { rejected: Some(reason) } => (format!("rejected: {reason}"), "danger"),
        Outcome::Pushed { rejected: None } => ("pushed".to_owned(), "muted"),
        Outcome::Status { files, .. } => (if files.is_empty() { "clean".to_owned() } else { format!("{} changed", files.len()) }, "muted"),
        Outcome::Diff { files, added, removed } => (format!("{} · +{added} −{removed}", n(*files, "file")), "muted"),
        Outcome::Log { commits } => (n(*commits, "commit"), "muted"),
        Outcome::Results(Some(count)) => (n(*count, "result"), "muted"),
        Outcome::Results(None) | Outcome::Done => (if look.kind == Kind::Mcp || look.kind == Kind::Other { "done".to_owned() } else { String::new() }, "muted"),
        Outcome::Failed(why) => (if look.kind == Kind::Edit || look.kind == Kind::Write { "failed".to_owned() } else { why.clone() }, "danger"),
    }
}

// Pictures. Each is a few nodes: a drawing, a bar or a row of chips.

/// One square of the diffstat, 7 points, in a tone.
fn square(tone: &str) -> Node {
    Node::new("Svg")
        .prop("viewBox", "0 0 8 8")
        .prop("size", 7)
        .prop("tone", tone)
        .prop("fill", "currentColor")
        .prop("stroke", "none")
        .prop("shapes", json!([["rect", { "x": 0, "y": 0, "width": 8, "height": 8, "rx": 1.5 }]]))
}

/// How many of the five squares are added lines: at least one each side that has lines.
pub fn squares_added(added: usize, removed: usize) -> usize {
    let total = added + removed;
    if total == 0 {
        return 0;
    }
    let mut green = (added * 5 + total / 2) / total;
    if added > 0 && green == 0 {
        green = 1;
    }
    if removed > 0 && green == 5 {
        green = 4;
    }
    green.min(5)
}

/// The five-square diffstat: green for added lines, red for removed, muted for the rest.
pub fn diffstat(added: usize, removed: usize) -> Node {
    let green = squares_added(added, removed);
    let red = if removed > 0 { (5 - green).max(1).min(5 - green.min(5)) } else { 0 };
    let squares = (0..5).map(|at| square(if at < green { "success" } else if at < green + red { "danger" } else { "muted" }));
    row().prop("gap", "xs").prop("align", "center").children(squares).key("diffstat")
}

/// A bar of segments, each `(share, tone)`, `width` points across: a pass and fail bar.
pub fn segments(parts: &[(usize, &str)], width: u32) -> Node {
    let total: usize = parts.iter().map(|(share, _)| *share).sum::<usize>().max(1);
    let live: Vec<&(usize, &str)> = parts.iter().filter(|(share, _)| *share > 0).collect();
    let spare = width.saturating_sub(2 * live.len().saturating_sub(1) as u32);
    let bar = row().prop("gap", "xs").prop("align", "center").prop("width", width);
    let cells = live.iter().map(|(share, tone)| {
        let points = ((*share as u32 * spare) / total as u32).max(4);
        stack().prop("width", points).child(meter("", 100.0, Some(tone)))
    });
    bar.children(cells).key("segments")
}

/// The search's four biggest files as small columns, in one drawing.
fn columns(files: &[(String, usize)]) -> Node {
    let top = files.iter().take(4).map(|(_, n)| *n).collect::<Vec<_>>();
    let most = top.iter().copied().max().unwrap_or(1).max(1) as f64;
    let shapes: Vec<serde_json::Value> = top
        .iter()
        .enumerate()
        .map(|(at, n)| {
            let height = (12.0 * *n as f64 / most).max(2.0);
            json!(["rect", { "x": at as f64 * 4.5, "y": 14.0 - height, "width": 3, "height": (height * 10.0).round() / 10.0, "rx": 1 }])
        })
        .collect();
    Node::new("Svg").prop("viewBox", "0 0 16 16").prop("size", 14).prop("tone", "info").prop("fill", "currentColor").prop("stroke", "none").prop("shapes", shapes)
}

/// The tiny picture a chat row shows before its summary, when its result has one.
pub fn row_picture(look: &Look) -> Option<Node> {
    match &look.outcome {
        Outcome::Search { files, counts: true, .. } => Some(columns(files)),
        Outcome::Changed { added, removed, .. } if look.kind == Kind::Edit => Some(diffstat(*added, *removed)),
        Outcome::Commit { added, removed, files, .. } if *files > 0 => Some(diffstat(*added, *removed)),
        Outcome::Tests { passed, failed, ignored, parsed: true, .. } => Some(segments(&[(*passed, "success"), (*failed, "danger"), (*ignored, "muted")], 44)),
        _ => None,
    }
}

/// A chip: a small label in a pill.
fn chip(label: impl Into<String>, tone: Option<&str>) -> Node {
    wings_plugin::ui::badge(label, tone)
}

/// A mono line of code in one tone.
fn mono(said: impl Into<String>, tone: &str) -> Node {
    text(said).prop("mono", true).prop("size", "small").prop("tone", tone).prop("truncate", true)
}

/// The picture of a finished call, as a Live card holds it: a few nodes under the card's header. `lines` is the output's own
/// text lines for a kind that shows them.
pub fn card_body(look: &Look, tool: &Tool) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    match &look.outcome {
        Outcome::Search { files, matches, counts } => {
            let most = files.first().map_or(1, |(_, n)| *n).max(1) as f64;
            for (path, n) in files.iter().take(4) {
                let name = path.rsplit_once('/').map_or(path.as_str(), |(_, name)| name);
                let folder = &path[..path.len() - name.len()];
                let words = row().prop("grow", true).prop("gap", "none").child(muted(folder).prop("mono", true).prop("size", "small").prop("truncate", true)).child(text(name).prop("mono", true).prop("size", "small").prop("truncate", true));
                let line = if *counts {
                    row().prop("gap", "s").prop("align", "center").child(words).child(stack().prop("width", 64).child(meter("", *n as f64 / most * 100.0, Some("info")))).child(muted(n.to_string()).prop("size", "small").prop("mono", true))
                } else {
                    row().prop("gap", "s").prop("align", "center").child(words)
                };
                nodes.push(line.key(format!("hit-{path}")));
            }
            let more = files.len().saturating_sub(4);
            let said = if *counts { format!("{} in {}", plural(*matches, "match").replace("matchs", "matches"), plural(files.len(), "file")) } else { plural(files.len(), "file") };
            nodes.push(muted(if more > 0 { format!("{said} · +{} more", plural(more, "file")) } else { said }).prop("size", "small").key("said"));
        }
        Outcome::Nothing => nodes.push(muted("No matches").prop("size", "small").key("none")),
        Outcome::Listing { names, folders } => {
            if look.kind == Kind::Find {
                for (folder, n) in folders.iter().take(3) {
                    nodes.push(
                        row()
                            .prop("gap", "s")
                            .prop("align", "center")
                            .child(mono(if folder.is_empty() { "./" } else { folder.as_str() }, "foreground").prop("grow", true))
                            .child(muted(n.to_string()).prop("size", "small").prop("mono", true))
                            .key(format!("folder-{folder}")),
                    );
                }
                nodes.push(muted(format!("{} in {}", plural(names.len(), "file"), plural(folders.len(), "folder"))).prop("size", "small").key("said"));
            } else {
                let chips = names.iter().take(6).map(|name| chip(name.as_str(), None).key(format!("entry-{name}")));
                nodes.push(row().prop("gap", "s").prop("wrap", true).children(chips).key("entries"));
                nodes.push(muted(plural(names.len(), "entry").replace("entrys", "entries")).prop("size", "small").key("said"));
            }
        }
        Outcome::Read { from, to, whole, head } => {
            nodes.push(muted(if *whole { format!("whole file · {}", plural((*to).max(1) as usize, "line")) } else { format!("lines {from} to {to}") }).prop("size", "small").prop("mono", true).key("range"));
            let first = *from;
            let shown = head.iter().enumerate().map(|(at, line)| {
                row()
                    .prop("gap", "s")
                    .prop("align", "baseline")
                    .child(muted((first + at as u64).to_string()).prop("mono", true).prop("size", "small"))
                    .child(mono(line.as_str(), "foreground").prop("grow", true))
                    .key(format!("line-{at}"))
            });
            nodes.extend(shown);
        }
        Outcome::Changed { added, removed, created } => {
            let counts = row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(if look.kind == Kind::Write { chip(if *created { "New file" } else { "Rewritten" }, None) } else { diffstat(*added, *removed) })
                .child(text(format!("+{added}")).prop("mono", true).prop("size", "small").prop("tone", "success"))
                .maybe((*removed > 0).then(|| text(format!("−{removed}")).prop("mono", true).prop("size", "small").prop("tone", "danger")));
            nodes.push(counts.key("counts"));
            if let Detail::Write { head, .. } = &tool.detail {
                nodes.extend(head.iter().take(2).enumerate().map(|(at, line)| mono(line.as_str(), "foreground").key(format!("line-{at}"))));
            }
        }
        Outcome::Tests { passed, failed, ignored, names, parsed, exit } => {
            if *parsed {
                nodes.push(segments(&[(*passed, "success"), (*failed, "danger"), (*ignored, "muted")], 220));
                let mut chips = vec![chip(format!("{passed} passed"), (*failed == 0).then_some("success"))];
                if *failed > 0 {
                    chips.push(chip(format!("{failed} failed"), Some("danger")));
                }
                if *ignored > 0 {
                    chips.push(chip(format!("{ignored} ignored"), None));
                }
                if let Some(code) = exit.filter(|code| *code != 0) {
                    chips.push(chip(format!("exit {code}"), Some("danger")));
                }
                nodes.push(row().prop("gap", "s").prop("wrap", true).children(chips).key("counts"));
            } else if let Some(code) = exit.filter(|code| *code != 0) {
                nodes.push(row().child(chip(format!("exit {code}"), Some("danger"))).key("counts"));
            }
            nodes.extend(names.iter().map(|name| mono(name.as_str(), "danger").key(format!("failed-{name}"))));
        }
        Outcome::Build { warnings, errors, first, exit } => {
            let mut chips = Vec::new();
            if *errors == 0 && exit.is_none_or(|code| code == 0) {
                chips.push(chip("Built", Some("success")));
            }
            if *warnings > 0 {
                chips.push(chip(plural(*warnings, "warning"), Some("warn")));
            }
            if *errors > 0 {
                chips.push(chip(plural(*errors, "error"), Some("danger")));
            }
            if let Some(code) = exit.filter(|code| *code != 0) {
                chips.push(chip(format!("exit {code}"), Some("danger")));
            }
            nodes.push(row().prop("gap", "s").prop("wrap", true).children(chips).key("counts"));
            if let Some(first) = first {
                let tone = if *errors > 0 { "danger" } else { "foreground" };
                nodes.extend(first.lines().take(2).enumerate().map(|(at, line)| mono(line, tone).key(format!("first-{at}"))));
                nodes.push(muted("The first one only").prop("size", "small").key("kept"));
            }
        }
        Outcome::Ran { exit, lines } => {
            // In a row: alone in the column the badge stretched its whole width.
            let said = muted(if *lines == 0 { "No output".to_owned() } else { plural(*lines, "line") + " of output" }).prop("size", "small");
            nodes.push(row().prop("gap", "s").prop("align", "center").child(chip(format!("exit {exit}"), Some(if *exit == 0 { "success" } else { "danger" }))).child(said).key("exit"));
        }
        Outcome::Commit { hash, message, branch, files, added, removed } => {
            nodes.push(row().prop("gap", "s").prop("align", "center").child(chip(hash.as_str(), Some("info"))).child(text(message.as_str()).prop("size", "small").prop("truncate", true).prop("grow", true)).key("commit"));
            if *files > 0 {
                nodes.push(
                    row()
                        .prop("gap", "s")
                        .prop("align", "center")
                        .child(diffstat(*added, *removed))
                        .child(text(format!("+{added}")).prop("mono", true).prop("size", "small").prop("tone", "success"))
                        .child(text(format!("−{removed}")).prop("mono", true).prop("size", "small").prop("tone", "danger"))
                        .child(muted(format!("{} · {branch}", plural(*files, "file"))).prop("size", "small").prop("truncate", true))
                        .key("stat"),
                );
            }
        }
        Outcome::Pushed { rejected } => match rejected {
            Some(reason) => nodes.push(mono(format!("! [rejected] ({reason})"), "danger").key("rejected")),
            None => nodes.push(muted("Pushed").prop("size", "small").key("said")),
        },
        Outcome::Status { branch, files } => {
            if !branch.is_empty() {
                nodes.push(mono(branch.as_str(), "foreground").key("branch"));
            }
            for (letter, path) in files.iter().take(4) {
                nodes.push(
                    row()
                        .prop("gap", "s")
                        .prop("align", "center")
                        .child(text(letter.to_string()).prop("mono", true).prop("size", "small").prop("weight", "strong").prop("tone", match letter { 'M' => "warn", 'A' | '?' => "success", 'D' => "danger", _ => "muted" }))
                        .child(mono(path.as_str(), "foreground").prop("grow", true))
                        .key(format!("file-{path}")),
                );
            }
            nodes.push(muted(if files.is_empty() { "Nothing to commit".to_owned() } else if files.len() > 4 { format!("+{} more", files.len() - 4) } else { plural(files.len(), "changed file") }).prop("size", "small").key("said"));
        }
        Outcome::Diff { files, added, removed } => {
            nodes.push(
                row()
                    .prop("gap", "s")
                    .prop("align", "center")
                    .child(diffstat(*added, *removed))
                    .child(text(format!("+{added}")).prop("mono", true).prop("size", "small").prop("tone", "success"))
                    .child(text(format!("−{removed}")).prop("mono", true).prop("size", "small").prop("tone", "danger"))
                    .child(muted(plural(*files, "file")).prop("size", "small"))
                    .key("stat"),
            );
        }
        Outcome::Log { commits } => nodes.push(muted(plural(*commits, "commit")).prop("size", "small").key("said")),
        Outcome::Results(count) => {
            if let Some(count) = count {
                nodes.push(muted(plural(*count, "result")).prop("size", "small").key("said"));
            }
        }
        Outcome::Failed(why) => nodes.push(mono(why.as_str(), "danger").key("failed")),
        Outcome::Done => {
            if matches!(look.kind, Kind::Fetch) {
                let (domain, path) = domain_and_path(&tool.summary);
                nodes.push(text(domain).prop("size", "small").key("domain"));
                if !path.is_empty() {
                    nodes.push(muted(path).prop("mono", true).prop("size", "small").prop("truncate", true).key("path"));
                }
            }
        }
        Outcome::Pending => {}
    }
    nodes
}

/// What a running call shows under its header, as far as its input says it.
pub fn running_body(look: &Look, tool: &Tool) -> Vec<Node> {
    let note = |said: &str| muted(said).prop("size", "small").key("waits");
    let mut nodes: Vec<Node> = Vec::new();
    match look.kind {
        Kind::Search => {
            let mut chips = vec![look.target.clone()];
            match tool.name.as_str() {
                "Grep" => {
                    chips.extend(tool.input.fields.iter().filter(|(name, value)| matches!(name.as_str(), "path" | "glob" | "type") && !value.is_empty()).map(|(_, value)| value.clone()));
                }
                _ => {
                    if let Detail::Command(command) = &tool.detail {
                        chips.extend(search_scope(command));
                    }
                }
            }
            chips.retain(|chip| !chip.is_empty());
            nodes.push(row().prop("gap", "s").prop("wrap", true).children(chips.into_iter().take(4).enumerate().map(|(at, label)| chip(label, None).prop("mono", true).key(format!("chip-{at}")))).key("chips"));
            nodes.push(note("Matches arrive when the search ends."));
        }
        Kind::Find | Kind::List => nodes.push(note("The list arrives when the call ends.")),
        Kind::Read => nodes.push(note("The text arrives when the read ends.")),
        Kind::Edit => {
            if let Detail::Diff(diff) = &tool.detail {
                nodes.push(
                    row()
                        .prop("gap", "s")
                        .prop("align", "center")
                        .child(diffstat(diff.added, diff.removed))
                        .child(text(format!("+{}", diff.added)).prop("mono", true).prop("size", "small").prop("tone", "success"))
                        .child(text(format!("−{}", diff.removed)).prop("mono", true).prop("size", "small").prop("tone", "danger"))
                        .key("stat"),
                );
            }
            nodes.push(note("Waiting for the file to be written"));
        }
        Kind::Write => {
            if let Detail::Write { lines, .. } = &tool.detail {
                nodes.push(chip(format!("+{}", plural(*lines, "line")), Some("success")).key("lines"));
            }
            nodes.push(note("Waiting for the file to be written"));
        }
        Kind::Tests | Kind::Build | Kind::Script | Kind::Command | Kind::Git => nodes.push(note("The result arrives when the run ends. Claude Code prints no output while a command runs.")),
        Kind::Fetch | Kind::Web => nodes.push(note("Claude Code fetches the page and answers the question Claude asked of it.")),
        Kind::Browser | Kind::Mcp | Kind::Other => {}
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::{Diff, Input};

    fn tool(name: &str, summary: &str, detail: Detail, output: Option<(&str, bool)>) -> Tool {
        Tool { id: "t".into(), name: name.into(), summary: summary.into(), output: output.map(|(text, failed)| (text.to_owned(), failed)), detail, input: Input::default(), images: Vec::new() }
    }

    fn bash(command: &str, output: Option<(&str, bool)>) -> Tool {
        tool("Bash", command, Detail::Command(command.to_owned()), output)
    }

    #[test]
    fn a_bash_command_is_classified_by_its_first_program_after_cd_env_and_the_build_queue() {
        let kind = |command: &str| classify_command(command).0;
        assert_eq!(kind("rg -n 'round\\(' src"), Kind::Search);
        assert_eq!(kind("cd /repo && grep -rn foo ."), Kind::Search);
        assert_eq!(kind("FOO=1 cargo test --lib cart"), Kind::Tests);
        assert_eq!(kind("sh scripts/build.sh cargo test --manifest-path a/Cargo.toml --lib cart"), Kind::Tests);
        assert_eq!(kind("sh scripts/build.sh sh plugins/build-rust.sh chat"), Kind::Build);
        assert_eq!(kind("pnpm test cart"), Kind::Tests);
        assert_eq!(kind("pnpm --dir plugins run build"), Kind::Build);
        assert_eq!(kind("npx vitest run"), Kind::Tests);
        assert_eq!(kind("sed -n '40,118p' src/cart/discount.ts"), Kind::Read);
        assert_eq!(kind("head -n 20 file.txt"), Kind::Read);
        assert_eq!(kind("ls -la src/cart"), Kind::List);
        assert_eq!(kind("git status --short"), Kind::Git);
        assert_eq!(kind("python3 - <<'PY'\nprint(1)\nPY"), Kind::Script);
        assert_eq!(kind("curl -s localhost:3000"), Kind::Command);
        assert_eq!(classify_command("python3 -c 'print(1)'").1, "python3 · inline");
        assert_eq!(classify_command("git -C /x commit -m hi").0, Kind::Git);
        assert_eq!(classify_command("git -C /x commit -m hi").1, "commit");
    }

    #[test]
    fn a_shell_command_that_writes_a_file_is_a_write_or_an_edit_of_that_file() {
        let class = |command: &str| {
            let (kind, target, _) = classify_command(command);
            (kind, target)
        };
        assert_eq!(class("cat > notes/plan.md <<'EOF'\n# Plan\nEOF"), (Kind::Write, "notes/plan.md".to_owned()));
        assert_eq!(class("cd /repo && cat <<'EOF' > /tmp/check.py\nprint(1)\nEOF"), (Kind::Write, "/tmp/check.py".to_owned()));
        assert_eq!(class("cat >>log.txt <<EOF\nmore\nEOF"), (Kind::Edit, "log.txt".to_owned()));
        assert_eq!(class("sed -i '' -e 's/old/new/' src/cart.rs"), (Kind::Edit, "src/cart.rs".to_owned()));
        assert_eq!(class("sed -i.bak 's/a/b/g' a.txt"), (Kind::Edit, "a.txt".to_owned()));
        // A redirect past a pipe belongs to the command after it.
        assert_eq!(class("cat a.txt | sort > sorted.txt").0, Kind::Read);
        assert_eq!(class("cat src/lib.rs"), (Kind::Read, "src/lib.rs".to_owned()));
    }

    /// A badge alone in the card's column stretched its whole width: each sits in a row, as wide as its label.
    #[test]
    fn an_exit_badge_sits_in_a_row_never_alone_in_the_column() {
        let ran = look(&bash("curl -s localhost:3000", Some(("ok\nfine", false))), "/r").unwrap();
        let tests = look(&bash("pnpm test", Some(("Exit code 2\nsomething broke", true))), "/r").unwrap();
        assert!(matches!(tests.outcome, Outcome::Tests { parsed: false, exit: Some(2), .. }), "{:?}", tests.outcome);
        for look in [ran, tests] {
            let tool = bash("x", None);
            let types: Vec<String> = card_body(&look, &tool).into_iter().map(|node| wings_plugin::ui::tree_json(node)["type"].as_str().unwrap_or_default().to_owned()).collect();
            assert!(!types.iter().any(|kind| kind == "Badge"), "{:?}: {types:?}", look.outcome);
        }
    }

    #[test]
    fn rg_output_becomes_match_counts_per_file_most_first() {
        let output = "src/cart/discount.ts:59:  return round(price) * rate\nsrc/cart/totals.ts:12:round(a)\nsrc/cart/discount.ts:61:round(b)\nsrc/cart/discount.ts:70:round(c)\n";
        let look = look(&bash("rg -n 'round\\(' src", Some((output, false))), "/repo").unwrap();
        assert_eq!(look.kind, Kind::Search);
        assert_eq!(look.outcome, Outcome::Search { files: vec![("src/cart/discount.ts".into(), 3), ("src/cart/totals.ts".into(), 1)], matches: 4, counts: true });
        assert_eq!(said(&look), ("4 matches in 2 files".to_owned(), "muted"));
        assert!(row_picture(&look).is_some());
    }

    #[test]
    fn a_grep_that_lists_files_has_a_file_count_and_no_bars_and_a_count_mode_has_both() {
        let found = look(&tool("Grep", "round", Detail::Search, Some(("Found 2 files\nsrc/a.ts\nsrc/b.ts", false))), "/r").unwrap();
        assert_eq!(said(&found).0, "2 files");
        assert!(row_picture(&found).is_none());
        let counted = look(&tool("Grep", "round", Detail::Search, Some(("src/a.ts:9\nsrc/b.ts:6\n\nFound 15 total occurrences across 2 files.", false))), "/r").unwrap();
        assert_eq!(said(&counted).0, "15 matches in 2 files");
    }

    #[test]
    fn a_search_that_finds_nothing_says_so_and_an_rg_error_keeps_its_text() {
        let none = look(&tool("Grep", "zzz", Detail::Search, Some(("No matches found", false))), "/r").unwrap();
        assert_eq!((none.outcome.clone(), said(&none).0), (Outcome::Nothing, "No matches".to_owned()));
        let exit_one = look(&bash("rg zzz src", Some(("Exit code 1", true))), "/r").unwrap();
        assert_eq!(exit_one.outcome, Outcome::Nothing);
        let error = look(&bash("rg '([unclosed' src", Some(("Exit code 2\nrg: regex parse error:\n    (\\[unclosed\nunclosed group", true))), "/r").unwrap();
        assert_eq!(error.outcome, Outcome::Failed("rg: regex parse error:".into()));
        assert_eq!(said(&error).1, "danger");
    }

    #[test]
    fn a_glob_groups_its_files_by_folder() {
        let look = look(&tool("Glob", "src/**/*.ts", Detail::Search, Some(("src/cart/a.ts\nsrc/cart/b.ts\nsrc/checkout/c.ts", false))), "/r").unwrap();
        assert_eq!(said(&look).0, "3 files in 2 folders");
        match look.outcome {
            Outcome::Listing { folders, .. } => assert_eq!(folders, vec![("src/cart/".to_owned(), 2), ("src/checkout/".to_owned(), 1)]),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_read_says_which_lines_it_showed_from_its_offset_and_limit_or_its_own_numbers() {
        let output = "    40→export function applyDiscount(cart, code) {\n    41→  const rate = rateFor(code)\n    42→  return 1\n    118→}";
        let ranged = look(&tool("Read", "/repo/src/cart/discount.ts", Detail::Read(Some("lines 40–118".into())), Some((output, false))), "/repo").unwrap();
        assert_eq!(ranged.target, "src/cart/discount.ts");
        assert_eq!(said(&ranged).0, "lines 40 to 118");
        let whole = look(&tool("Read", "/repo/a.ts", Detail::Read(None), Some(("     1→a\n     2→b\n     3→c", false))), "/repo").unwrap();
        assert_eq!(said(&whole).0, "whole file · 3 lines");
        let sed = look(&bash("sed -n '10,12p' src/a.ts", Some(("one\ntwo\nthree", false))), "/r").unwrap();
        assert_eq!(said(&sed).0, "lines 10 to 12");
        let missing = look(&tool("Read", "/repo/nope.ts", Detail::Read(None), Some(("File does not exist.", true))), "/repo").unwrap();
        assert_eq!(said(&missing), ("File does not exist.".to_owned(), "danger"));
    }

    #[test]
    fn an_edit_has_a_diffstat_of_five_squares_and_a_write_says_new_file() {
        let diff = Diff { added: 14, removed: 5, lines: Vec::new(), more: 0 };
        let edit = look(&tool("Edit", "/repo/src/a.ts", Detail::Diff(diff), Some(("The file has been updated", false))), "/repo").unwrap();
        assert_eq!(said(&edit).0, "+14 −5");
        assert_eq!(squares_added(14, 5), 4);
        assert_eq!(squares_added(10, 0), 5);
        assert_eq!(squares_added(1, 50), 1);
        assert_eq!(squares_added(50, 1), 4);
        assert!(row_picture(&edit).is_some());
        let write = look(&tool("Write", "/repo/t.ts", Detail::Write { lines: 42, head: vec![] }, Some(("File created successfully at: /repo/t.ts", false))), "/repo").unwrap();
        assert_eq!(said(&write).0, "+42 new file");
        let failed = look(&tool("Edit", "/repo/a.ts", Detail::Diff(Diff::default()), Some(("String to replace not found in file.", true))), "/repo").unwrap();
        assert_eq!(said(&failed), ("failed".to_owned(), "danger"));
    }

    #[test]
    fn cargo_vitest_and_jest_summaries_become_counts_and_failed_names_are_listed() {
        let cargo = "running 40 tests\ntest cart::rounds_after_discount ... FAILED\ntest cart::keeps_cent_on_refund ... FAILED\ntest cart::ok ... ok\n\ntest result: FAILED. 38 passed; 2 failed; 1 ignored; 0 measured; 0 filtered out; finished in 6.2s\n";
        let ran = look(&bash("cargo test cart", Some((&format!("Exit code 101\n{cargo}"), true))), "/r").unwrap();
        assert_eq!(ran.outcome, Outcome::Tests { passed: 38, failed: 2, ignored: 1, names: vec!["cart::rounds_after_discount".into(), "cart::keeps_cent_on_refund".into()], parsed: true, exit: Some(101) });
        assert_eq!(said(&ran), ("38 passed, 2 failed".to_owned(), "danger"));
        assert!(ran.bad());
        let vitest = look(&bash("pnpm test cart", Some((" Test Files  6 passed (6)\n      Tests  41 passed (41)\n   Duration  2.8s", false))), "/r").unwrap();
        assert_eq!(said(&vitest), ("41 passed".to_owned(), "muted"));
        let vitest_bad = look(&bash("npx vitest run", Some(("Exit code 1\n FAIL  src/a.test.ts > rounds\n      Tests  2 failed | 38 passed (40)", true))), "/r").unwrap();
        assert_eq!(said(&vitest_bad).0, "38 passed, 2 failed");
        let jest = look(&bash("npx jest", Some(("Tests:       2 failed, 38 passed, 40 total\nTime: 3s", false))), "/r").unwrap();
        assert!(matches!(jest.outcome, Outcome::Tests { passed: 38, failed: 2, .. }));
        let unknown = look(&bash("pnpm test", Some(("Exit code 1\nboom", true))), "/r").unwrap();
        assert_eq!(said(&unknown), ("failed · exit 1".to_owned(), "danger"));
    }

    #[test]
    fn two_cargo_test_binaries_add_up() {
        let output = "test result: ok. 3 passed; 0 failed; 0 ignored;\ntest result: ok. 4 passed; 0 failed; 1 ignored;";
        let look = look(&bash("cargo test", Some((output, false))), "/r").unwrap();
        assert!(matches!(look.outcome, Outcome::Tests { passed: 7, failed: 0, ignored: 1, .. }));
    }

    #[test]
    fn a_build_counts_its_warnings_and_keeps_the_first_with_its_place() {
        let output = "warning: unused import: `Cents`\n  --> src/cart/format.ts:3\nwarning: unused variable\n  --> src/x.rs:1\nwarning: `cart` (lib) generated 2 warnings\n    Finished dev profile";
        let built = look(&bash("sh scripts/build.sh cargo build", Some((output, false))), "/r").unwrap();
        assert_eq!(built.kind, Kind::Build);
        assert_eq!(said(&built), ("2 warnings".to_owned(), "warn"));
        match built.outcome {
            Outcome::Build { first, .. } => assert_eq!(first.unwrap(), "warning: unused import: `Cents`\n--> src/cart/format.ts:3"),
            other => panic!("{other:?}"),
        }
        let clean = look(&bash("cargo check", Some(("    Finished dev profile", false))), "/r").unwrap();
        assert_eq!(said(&clean).0, "Built");
        let broken = look(&bash("cargo build", Some(("Exit code 101\nerror[E0425]: cannot find value `x`\nerror: could not compile `cart`", true))), "/r").unwrap();
        assert_eq!(said(&broken), ("1 error".to_owned(), "danger"));
    }

    #[test]
    fn a_script_says_its_exit_code_and_how_many_lines_it_printed() {
        let ok = look(&bash("python3 -c 'print(1)'", Some(("42 orders\nworst: 1187\nend", false))), "/r").unwrap();
        assert_eq!((ok.kind, said(&ok).0.as_str()), (Kind::Script, "exit 0 · 3 lines of output"));
        let bad = look(&bash("curl -s localhost:3000", Some(("Exit code 7\ncurl: (7) Failed to connect", true))), "/r").unwrap();
        assert_eq!(said(&bad), ("exit 7".to_owned(), "danger"));
    }

    #[test]
    fn ls_counts_its_entries() {
        let listed = look(&bash("ls src/cart", Some(("discount.ts\ntotals.ts\nformat.ts\nindex.ts\nrules", false))), "/r").unwrap();
        assert_eq!((listed.target.as_str(), said(&listed).0.as_str()), ("src/cart", "5 entries"));
    }

    #[test]
    fn a_git_commit_names_its_hash_message_and_diffstat_and_a_rejected_push_says_why() {
        let output = "[fix/discount-cents a3f9c21] Round once, after the discount\n 2 files changed, 18 insertions(+), 6 deletions(-)\n";
        let commit = look(&bash("git commit -m 'Round once, after the discount'", Some((output, false))), "/r").unwrap();
        assert_eq!(commit.outcome, Outcome::Commit { hash: "a3f9c21".into(), message: "Round once, after the discount".into(), branch: "fix/discount-cents".into(), files: 2, added: 18, removed: 6 });
        assert_eq!(commit.target, "a3f9c21 Round once, after the discount");
        assert_eq!(said(&commit).0, "+18 −6 · 2 files");
        let push = look(&bash("git push origin fix/discount-cents", Some(("Exit code 1\nTo github.com:x/y.git\n ! [rejected]        fix/discount-cents -> fix/discount-cents (fetch first)\nerror: failed to push some refs", true))), "/r").unwrap();
        assert_eq!(push.outcome, Outcome::Pushed { rejected: Some("fetch first".into()) });
        assert_eq!(said(&push), ("rejected: fetch first".to_owned(), "danger"));
        assert_eq!(push.target, "origin fix/discount-cents");
        let status = look(&bash("git status --short -sb", Some(("## fix/discount-cents...origin/x [ahead 2]\n M src/cart/discount.ts\n?? tests/new.ts", false))), "/r").unwrap();
        assert_eq!(said(&status).0, "2 changed");
        // Output cut short or with a wide letter where the code is reads as nothing, never a panic.
        for body in [" M", " D", "Mé x"] {
            look(&bash("git status --short", Some((body, false))), "/r").unwrap();
        }
        let diff = look(&bash("git diff", Some(("diff --git a/a b/a\n--- a/a\n+++ b/a\n@@\n-old\n+new\n+newer", false))), "/r").unwrap();
        assert_eq!(said(&diff).0, "1 file · +2 −1");
        let log = look(&bash("git log --oneline -3", Some(("a1 one\nb2 two\nc3 three", false))), "/r").unwrap();
        assert_eq!(said(&log).0, "3 commits");
    }

    #[test]
    fn web_calls_show_their_domain_and_results() {
        let fetch = look(&tool("WebFetch", "https://docs.example-framework.dev/guide/rounding", Detail::Plain, Some(("Halves round to even.", false))), "/r").unwrap();
        assert_eq!(fetch.target, "docs.example-framework.dev");
        assert_eq!(domain_and_path("https://www.a.dev/x/y?q=1"), ("a.dev".to_owned(), "/x/y".to_owned()));
        let web = look(&tool("WebSearch", "half to even", Detail::Plain, Some(("Links: [{\"title\":\"a\",\"url\":\"u\"},{\"title\":\"b\",\"url\":\"v\"}]", false))), "/r").unwrap();
        assert_eq!(said(&web).0, "2 results");
    }

    #[test]
    fn browser_and_mcp_calls_get_a_verb_from_their_tool_and_say_done_or_the_error() {
        let click = look(&tool("mcp__wings__browser__click", "Place order", Detail::Plain, Some(("Clicked", false))), "/r").unwrap();
        assert_eq!((click.kind, click.past.as_str()), (Kind::Browser, "Clicked"));
        let tasks = look(&tool("mcp__wings__tasks__update", "WIN-412", Detail::Plain, Some(("Updated", false))), "/r").unwrap();
        assert_eq!((tasks.kind, tasks.past.as_str(), tasks.target.as_str(), said(&tasks).0.as_str()), (Kind::Mcp, "tasks", "update WIN-412", "done"));
        let failed = look(&tool("mcp__x__go", "a", Detail::Plain, Some(("Element not found", true))), "/r").unwrap();
        assert_eq!(said(&failed), ("Element not found".to_owned(), "danger"));
    }

    #[test]
    fn chrome_devtools_and_browse_plugin_calls_are_browser_steps() {
        let step = |name: &str| {
            let look = look(&tool(name, "", Detail::Plain, Some(("ok", false))), "/r").unwrap();
            (look.kind, look.name)
        };
        assert_eq!(step("mcp__chrome-devtools__click"), (Kind::Browser, "Click".to_owned()));
        assert_eq!(step("mcp__plugin_dev-core_chrome-devtools__navigate_page"), (Kind::Browser, "Navigate".to_owned()));
        assert_eq!(step("mcp__chrome-devtools__new_page"), (Kind::Browser, "Navigate".to_owned()));
        assert_eq!(step("mcp__chrome-devtools__take_snapshot"), (Kind::Browser, "Snapshot".to_owned()));
        assert_eq!(step("mcp__chrome-devtools__take_screenshot"), (Kind::Browser, "Screenshot".to_owned()));
        assert_eq!(step("mcp__chrome-devtools__evaluate_script"), (Kind::Browser, "Run script".to_owned()));
        assert_eq!(step("mcp__chrome-devtools__press_key"), (Kind::Browser, "Press".to_owned()));
        assert_eq!(step("mcp__plugin_dev-core_browse__snapshot"), (Kind::Browser, "Snapshot".to_owned()));
        assert_eq!(step("mcp__browse__click"), (Kind::Browser, "Click".to_owned()));
        assert_eq!(step("mcp__wings__tasks__update").0, Kind::Mcp);
    }

    #[test]
    fn a_call_drawn_elsewhere_has_no_look() {
        assert!(look(&tool("Task", "Survey", Detail::Plain, None), "/r").is_none());
        assert!(look(&tool("TodoWrite", "", Detail::Plain, None), "/r").is_none());
    }

    #[test]
    fn a_call_with_no_result_is_pending_and_says_nothing() {
        let running = look(&bash("cargo test", None), "/r").unwrap();
        assert_eq!((running.outcome.clone(), said(&running).0), (Outcome::Pending, String::new()));
        assert!(row_picture(&running).is_none());
    }
}

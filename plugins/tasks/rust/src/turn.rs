//! Each agent turn as Wings sees it, from a session's message to the end of its turn: the commit the checkout was on when
//! the message arrived, the files the agent edited and the `git commit`s it ran while it worked. At the end, the commits it
//! made, the files it changed and its last words go on the issue it worked on (`claude_hooks::stop`).

use wings_plugin::paths;
use crate::domain::{Issue, Status};
use serde_json::Value;
use std::{cell::RefCell, collections::HashMap};
use wings_plugin::git;

/// A turn while it runs. Main keeps it in memory: a turn Wings restarted in the middle of isn't recorded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn {
    /// When its message arrived.
    pub started: f64,
    /// The repo's top folder and the commit it was on then; none outside a repo.
    pub root: Option<String>,
    pub head: Option<String>,
    /// The files its edits named, as the tools gave them.
    pub edited: Vec<String>,
    /// The Bash commands that ran `git commit`.
    pub commits: Vec<String>,
}

impl Turn {
    /// Whether it did anything worth recording.
    pub fn worked(&self) -> bool {
        !self.edited.is_empty() || !self.commits.is_empty()
    }
}

thread_local! {
    static TURNS: RefCell<HashMap<String, Turn>> = RefCell::new(HashMap::new());
}

/// Starts `session`'s turn, and gives back the one it had, which never reached its end.
pub fn start(session: &str, turn: Turn) -> Option<Turn> {
    TURNS.with(|turns| turns.borrow_mut().insert(session.to_owned(), turn))
}

/// Ends `session`'s turn: gives it back, and keeps a fresh one from the same start, for when a stop hook sends Claude on.
pub fn end(session: &str) -> Option<Turn> {
    TURNS.with(|turns| {
        let mut turns = turns.borrow_mut();
        let turn = turns.get_mut(session)?;
        let fresh = Turn { edited: Vec::new(), commits: Vec::new(), ..turn.clone() };
        Some(std::mem::replace(turn, fresh))
    })
}

/// Notes what a tool call about to run adds to its session's turn: a file it edits, or a `git commit` it runs.
pub fn note(input: &Value) {
    let Some(session) = input["session_id"].as_str() else { return };
    let tool = &input["tool_input"];
    let (file, command) = match input["tool_name"].as_str() {
        Some("Edit" | "Write" | "MultiEdit") => (tool["file_path"].as_str(), None),
        Some("NotebookEdit") => (tool["notebook_path"].as_str(), None),
        Some("Bash" | "PowerShell") => (None, tool["command"].as_str().filter(|c| runs_git_commit(c))),
        _ => return,
    };
    TURNS.with(|turns| {
        let mut turns = turns.borrow_mut();
        let Some(turn) = turns.get_mut(session) else { return };
        if let Some(file) = file.filter(|f| !turn.edited.iter().any(|e| e == f)) {
            turn.edited.push(file.to_owned());
        }
        turn.commits.extend(command.map(str::to_owned));
    })
}

/// Whether a shell command runs `git commit`, with options before it or not (`git -C web commit`).
pub fn runs_git_commit(command: &str) -> bool {
    let words: Vec<&str> = command.split(|c: char| c.is_whitespace() || matches!(c, ';' | '&' | '|' | '(' | ')')).filter(|w| !w.is_empty()).collect();
    words.iter().enumerate().any(|(at, word)| {
        if *word != "git" && !word.ends_with("/git") {
            return false;
        }
        let mut rest = words[at + 1..].iter();
        while let Some(next) = rest.next() {
            match *next {
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" => drop(rest.next()),
                option if option.starts_with('-') => {}
                command => return command == "commit",
            }
        }
        false
    })
}

/// The repo's top folder and its HEAD in `cwd`, as the turn starts.
pub async fn where_it_starts(cwd: &str) -> (Option<String>, Option<String>) {
    let Ok(out) = git::run(cwd, &["rev-parse", "--show-toplevel", "HEAD"]).await else { return (None, None) };
    let mut lines = out.stdout.lines().map(str::trim).filter(|l| !l.is_empty());
    let root = lines.next().map(str::to_owned);
    (root, (out.code == 0).then(|| lines.next().map(str::to_owned)).flatten())
}

/// What a turn left: the commits it made, its files with what changed in each, and the ones of those not committed.
#[derive(Debug, Default, PartialEq)]
pub struct Ended {
    pub commits: Vec<String>,
    pub files: Vec<(String, String)>,
    pub uncommitted: Vec<String>,
}

/// Reads from git what `turn` left. A git call that fails leaves out what it would have told.
pub async fn ended<'a>(turn: &'a Turn) -> Ended {
    let Some(root) = turn.root.as_deref() else { return Ended::default() };
    let made = match (&turn.head, turn.commits.is_empty()) {
        (Some(head), false) => {
            let range = format!("{head}..HEAD");
            let log = git::run(root, &["log", "-z", "--format=%H%x1f%s", "--name-only", &range]).await;
            made_by(&turn.commits, &log.ok().filter(|o| o.code == 0).map(|o| commits_of(&o.stdout)).unwrap_or_default())
        }
        _ => Vec::new(),
    };
    let paths = paths_of(root, &turn.edited, &made);
    if paths.is_empty() {
        return Ended { commits: made.into_iter().map(|c| c.hash).collect(), ..Ended::default() };
    }
    let since = turn.head.as_deref().unwrap_or("HEAD");
    let with = |args: &[&'a str]| args.iter().copied().chain(paths.iter().map(String::as_str)).collect::<Vec<&str>>();
    let diff = git::run(root, &with(&["diff", "--numstat", "-z", "--no-ext-diff", since, "--"])).await;
    let status = git::run(root, &with(&["status", "--porcelain", "-z", "--untracked-files=all", "--"])).await;
    let stdout = |out: Result<git::Output, String>| out.ok().filter(|o| o.code == 0).map(|o| o.stdout).unwrap_or_default();
    let (counts, status) = (counts_of(&stdout(diff)), status_of(&stdout(status)));
    let mut files = Vec::new();
    for path in &paths {
        let what = match (counts.iter().find(|(p, _)| p == path), status.iter().find(|(p, _)| p == path)) {
            (Some((_, Some((added, removed)))), _) => format!("changed (+{added} -{removed})"),
            (Some((_, None)), _) => "changed".to_owned(),
            (None, Some((_, true))) => "new file".to_owned(),
            // No change since the turn started: undone, or an edit you refused.
            _ => continue,
        };
        files.push((path.clone(), what));
    }
    let uncommitted = files.iter().map(|(p, _)| p.clone()).filter(|p| status.iter().any(|(s, _)| s == p)).collect();
    Ended { commits: made.into_iter().map(|c| c.hash).collect(), files, uncommitted }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub hash: String,
    pub subject: String,
    pub files: Vec<String>,
}

/// `git log -z --format=%H%x1f%s --name-only`: each commit's `hash\x1fsubject`, then its files, all ended by NUL.
pub fn commits_of(out: &str) -> Vec<Commit> {
    let mut commits: Vec<Commit> = Vec::new();
    for part in out.split('\0').map(|p| p.trim_start_matches('\n')).filter(|p| !p.is_empty()) {
        match part.split_once('\x1f') {
            Some((hash, subject)) => commits.push(Commit { hash: hash.to_owned(), subject: subject.to_owned(), files: Vec::new() }),
            None => {
                if let Some(last) = commits.last_mut() {
                    last.files.push(part.to_owned());
                }
            }
        }
    }
    commits
}

/// The commits whose subject is in a `git commit` command the session ran. The shell's quotes and backslashes around it
/// are left out on both sides.
pub fn made_by(commands: &[String], log: &[Commit]) -> Vec<Commit> {
    let plain = |text: &str| text.chars().filter(|c| !matches!(c, '\\' | '"' | '\'')).collect::<String>();
    let commands: Vec<String> = commands.iter().map(|c| plain(c)).collect();
    log.iter()
        .filter(|commit| {
            let subject = plain(commit.subject.trim());
            !subject.is_empty() && commands.iter().any(|c| c.contains(&subject))
        })
        .cloned()
        .collect()
}

/// The turn's files from the repo's top: the ones it edited inside the repo, then the ones its commits changed.
pub fn paths_of(root: &str, edited: &[String], made: &[Commit]) -> Vec<String> {
    let inside = |path: &String| {
        // git writes its root and its files with `/`, Claude Code a Windows path with backslashes.
        let relative = paths::rest_as_git(root, path)?;
        (!relative.is_empty() && !relative.split('/').any(|p| p == "..")).then(|| relative.into_owned())
    };
    let mut paths: Vec<String> = Vec::new();
    for path in edited.iter().filter_map(inside).chain(made.iter().flat_map(|c| c.files.iter().cloned())) {
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

/// `git diff --numstat -z`: each path with the lines added and removed, none for a binary file. A rename gives its new path.
pub fn counts_of(out: &str) -> Vec<(String, Option<(u64, u64)>)> {
    let mut parts = out.split('\0');
    let mut rows = Vec::new();
    while let Some(row) = parts.next() {
        let mut fields = row.trim_start_matches('\n').splitn(3, '\t');
        let (Some(added), Some(removed), Some(path)) = (fields.next(), fields.next(), fields.next()) else { continue };
        let path = if path.is_empty() { parts.nth(1).unwrap_or_default() } else { path };
        rows.push((path.to_owned(), added.parse().ok().zip(removed.parse().ok())));
    }
    rows
}

/// `git status --porcelain -z`: each path not committed, and whether git doesn't track it yet. A rename's old path follows it.
pub fn status_of(out: &str) -> Vec<(String, bool)> {
    let mut parts = out.split('\0');
    let mut rows = Vec::new();
    while let Some(row) = parts.next() {
        let (Some(code), Some(path)) = (row.get(..2), row.get(3..)) else { continue };
        if code.starts_with('R') || code.starts_with('C') {
            parts.next();
        }
        rows.push((path.to_owned(), code == "??"));
    }
    rows
}

/// In progress or in review: the statuses that say someone is working on it.
pub fn is_live(issue: &Issue) -> bool {
    matches!(issue.status, Status::InProgress | Status::InReview)
}

/// The issue a turn goes on. The one the session touched since the turn started, whatever its status, since
/// closing it is often the turn's last step; without `started`, the session's most recently updated one if it is in progress
/// or in review. Either way a child of that issue the session touched as well wins over it, so an epic logged last doesn't
/// take its task's files.
pub fn turn_issue<'a>(issues: &'a [Issue], session_id: &str, started: Option<f64>) -> Option<&'a Issue> {
    let seen = |i: &Issue| i.sessions.iter().find(|s| s.id == session_id).map_or(-1.0, |s| s.seen);
    let mine: Vec<&Issue> = issues.iter().filter(|i| seen(i) >= 0.0).collect();
    let pick = |list: Vec<&'a Issue>, by: &dyn Fn(&Issue) -> f64| -> Option<&'a Issue> {
        let mut sorted = list;
        sorted.sort_by(|a, b| by(b).total_cmp(&by(a)));
        let first = *sorted.first()?;
        Some(sorted.iter().copied().find(|i| i.parent.as_deref() == Some(&first.key)).unwrap_or(first))
    };
    if let Some(started) = started {
        if let Some(turn) = pick(mine.iter().copied().filter(|i| seen(i) >= started).collect(), &seen) {
            return Some(turn);
        }
    }
    let latest = pick(mine.clone(), &|i| i.updated_at)?;
    is_live(latest).then(|| pick(mine.iter().copied().filter(|i| is_live(i)).collect(), &|i| i.updated_at)).flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{IssueType, SessionRef};
    use serde_json::json;
    use wings_plugin::{host::testing, task::block_on};

    fn issue(key: &str, status: Status, updated_at: f64, ids: &[&str], parent: Option<&str>) -> Issue {
        Issue {
            key: key.into(),
            title: String::new(),
            description: None,
            status,
            kind: IssueType::Task,
            priority: None,
            parent: parent.map(Into::into),
            related: None,
            blocked_by: None,
            links: None,
            files: None,
            sessions: ids.iter().map(|id| SessionRef { id: (*id).into(), name: None, kind: None, seen: 1.0, last: None }).collect(),
            log: vec![],
            created_at: 0.0,
            updated_at,
        }
    }

    fn seen(key: &str, status: Status, seen: f64, parent: Option<&str>) -> Issue {
        let mut i = issue(key, status, seen, &["s"], parent);
        i.sessions[0].seen = seen;
        i
    }

    fn key(issues: &[Issue], started: Option<f64>) -> Option<String> {
        turn_issue(issues, "s", started).map(|i| i.key.clone())
    }

    #[test]
    fn the_issue_is_the_sessions_latest_and_only_while_it_is_in_progress_or_in_review() {
        let pick = |issues: &[Issue], id: &str| turn_issue(issues, id, None).map(|i| i.key.clone());
        assert_eq!(pick(&[issue("A-1", Status::InProgress, 1.0, &["s"], None), issue("A-2", Status::InReview, 5.0, &["s"], None), issue("A-3", Status::InProgress, 9.0, &["other"], None)], "s"), Some("A-2".into()));
        assert_eq!(pick(&[issue("A-1", Status::InProgress, 1.0, &["s"], None), issue("A-2", Status::Done, 5.0, &["s"], None)], "s"), None);
        assert_eq!(pick(&[issue("A-1", Status::Todo, 1.0, &["s"], None)], "s"), None);
        assert_eq!(pick(&[issue("A-1", Status::InProgress, 1.0, &["s"], None)], "unknown"), None);
    }

    #[test]
    fn an_issue_the_session_touched_this_turn_gets_it_closed_or_not_started_and_its_child_beats_it() {
        // Closed as the turn's last step, while an older issue is still in progress.
        assert_eq!(key(&[seen("A-1", Status::InProgress, 50.0, None), seen("A-2", Status::Done, 120.0, None)], Some(100.0)), Some("A-2".into()));
        assert_eq!(key(&[seen("A-1", Status::Todo, 120.0, None)], Some(100.0)), Some("A-1".into()));
        // The epic was logged last, but the turn worked on its task.
        assert_eq!(key(&[seen("E-1", Status::InProgress, 130.0, None), seen("A-3", Status::InProgress, 110.0, Some("E-1"))], Some(100.0)), Some("A-3".into()));
        assert_eq!(key(&[seen("E-1", Status::InProgress, 130.0, None), seen("A-3", Status::InProgress, 90.0, Some("E-1"))], Some(100.0)), Some("E-1".into()), "a child from an earlier turn doesn't count");
        // Nothing touched this turn: the latest issue, only while it is live.
        assert_eq!(key(&[seen("A-1", Status::InProgress, 50.0, None), seen("A-2", Status::Done, 60.0, None)], Some(100.0)), None);
        assert_eq!(key(&[seen("E-1", Status::InProgress, 60.0, None), seen("A-3", Status::InReview, 50.0, Some("E-1"))], Some(100.0)), Some("A-3".into()));
    }

    #[test]
    fn a_turn_notes_the_files_its_edits_name_and_its_git_commits_and_a_stop_starts_it_again_from_the_same_commit() {
        let call = |tool: &str, input: Value| note(&json!({ "session_id": "n-1", "tool_name": tool, "tool_input": input }));
        call("Edit", json!({ "file_path": "/w/a.rs" }));
        assert_eq!(end("n-1"), None, "no turn without a message first");
        start("n-1", Turn { started: 5.0, root: Some("/w".into()), head: Some("abc".into()), ..Turn::default() });
        call("Edit", json!({ "file_path": "/w/a.rs" }));
        call("Write", json!({ "file_path": "/w/b.rs" }));
        call("MultiEdit", json!({ "file_path": "/w/a.rs" }));
        call("NotebookEdit", json!({ "notebook_path": "/w/n.ipynb" }));
        call("Read", json!({ "file_path": "/w/c.rs" }));
        call("Bash", json!({ "command": "cargo test" }));
        call("Bash", json!({ "command": "git add a.rs && git commit -m \"Fix: a\"" }));
        let turn = end("n-1").unwrap();
        assert_eq!(turn.edited, ["/w/a.rs", "/w/b.rs", "/w/n.ipynb"]);
        assert_eq!(turn.commits, ["git add a.rs && git commit -m \"Fix: a\""]);
        assert_eq!(end("n-1"), Some(Turn { started: 5.0, root: Some("/w".into()), head: Some("abc".into()), ..Turn::default() }));
        assert!(start("n-1", Turn::default()).is_some_and(|left| !left.worked()));
    }

    #[test]
    fn a_git_commit_is_found_with_options_before_it_and_not_in_other_words() {
        for yes in ["git commit -m x", "rtk git commit -am x", "git -C web commit -m x", "/usr/bin/git -c a=b commit", "cd web && git commit -F -", "(git commit)"] {
            assert!(runs_git_commit(yes), "{yes}");
        }
        for no in ["git log --grep commit", "git status", "gitcommit", "git -C commit status"] {
            assert!(!runs_git_commit(no), "{no}");
        }
    }

    #[test]
    fn git_is_read_as_it_prints() {
        // As git 2.50 printed them for a scratch repo, NUL and all.
        let log = "d9ef506\x1fChat 0.1: it's \"quoted\"\0\nc.txt\02f6ea53\x1fAdd: two files\0\nc.txt\0d/a b.txt\0";
        assert_eq!(commits_of(log), [Commit { hash: "d9ef506".into(), subject: "Chat 0.1: it's \"quoted\"".into(), files: vec!["c.txt".into()] }, Commit { hash: "2f6ea53".into(), subject: "Add: two files".into(), files: vec!["c.txt".into(), "d/a b.txt".into()] }]);
        assert_eq!(counts_of("3\t0\tc.txt\0-\t-\timg.png\01\t1\t\0old.rs\0new.rs\0"), [("c.txt".into(), Some((3, 0))), ("img.png".into(), None), ("new.rs".into(), Some((1, 1)))]);
        assert_eq!(status_of(" M c.txt\0?? u/x.rs\0R  new.rs\0old.rs\0"), [("c.txt".into(), false), ("u/x.rs".into(), true), ("new.rs".into(), false)]);
    }

    #[test]
    fn a_turns_commits_are_the_ones_its_commands_made_whatever_the_shell_quoting() {
        let log = commits_of("aaa\x1fChat 0.1: it's \"quoted\"\0\nc.txt\0bbb\x1fSomeone else's work\0\nd.txt\0ccc\x1f\0");
        let commands = ["git commit -m 'Chat 0.1: it'\\''s \"quoted\"'".to_owned(), "git commit -m \"$(cat <<'EOF'\nAdd: two files\n\nBody\nEOF\n)\"".to_owned()];
        assert_eq!(made_by(&commands, &log).iter().map(|c| c.hash.as_str()).collect::<Vec<_>>(), ["aaa"]);
        let made = made_by(&commands, &commits_of("ddd\x1fAdd: two files\0\nx/y.rs\0"));
        assert_eq!(paths_of("/w", &["/w/a.rs".into(), "/other/b.rs".into(), "/w/../c.rs".into(), "/wx/d.rs".into(), "/w/a.rs".into()], &made), ["a.rs", "x/y.rs"]);
    }

    #[test]
    fn a_windows_file_claude_edited_is_named_as_git_names_it_and_powershell_commits_count() {
        let edited = [r"C:\Users\me\shop\src\a.rs".to_owned(), r"C:\Users\me\shop-two\b.rs".to_owned(), r"C:\Users\me\shop\..\c.rs".to_owned()];
        assert_eq!(paths_of("C:/Users/me/shop", &edited, &[]), ["src/a.rs"]);
        start("win", Turn::default());
        note(&json!({ "session_id": "win", "tool_name": "PowerShell", "tool_input": { "command": "git commit -m \"Fix: a\"" } }));
        assert_eq!(end("win").map(|turn| turn.commits.len()), Some(1));
    }

    #[test]
    fn the_end_of_a_turn_reads_its_commits_files_and_what_isnt_committed_from_git() {
        testing::answer(|method, params| {
            assert_eq!((method, params["program"].as_str(), params["cwd"].as_str()), ("exec", Some("git"), Some("/w")));
            let args: Vec<&str> = params["args"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
            let stdout = match args[0] {
                "log" => "aaa\x1fFix: a\0\na.rs\0bbb\x1fNot mine\0\nz.rs\0",
                "diff" => {
                    assert_eq!(args[..6], ["diff", "--numstat", "-z", "--no-ext-diff", "h0", "--"]);
                    assert_eq!(args[6..], ["b.rs", "gone.rs", "a.rs"]);
                    "4\t1\ta.rs\02\t0\tb.rs\0"
                }
                "status" => " M b.rs\0?? new.rs\0",
                other => panic!("{other}"),
            };
            Ok(json!({ "code": 0, "stdout": stdout, "stderr": "" }))
        });
        let turn = Turn { started: 1.0, root: Some("/w".into()), head: Some("h0".into()), edited: vec!["/w/b.rs".into(), "/w/gone.rs".into()], commits: vec!["git commit -m \"Fix: a\"".into()] };
        let out = block_on({
            let turn = turn.clone();
            async move { ended(&turn).await }
        });
        assert_eq!(out, Ended { commits: vec!["aaa".into()], files: vec![("b.rs".into(), "changed (+2 -0)".into()), ("a.rs".into(), "changed (+4 -1)".into())], uncommitted: vec!["b.rs".into()] });
        assert_eq!(block_on(async move { ended(&Turn { root: None, ..turn }).await }), Ended::default(), "outside a repo there is nothing to read");
    }
}

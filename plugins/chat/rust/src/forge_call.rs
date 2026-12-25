//! What a `gh` command that opens, merges, checks or comments on a pull request, files an issue or cuts a release said, for
//! `forge_card.rs`. The number and the address come from what gh printed, the title, the branches and the tag from the
//! command's own flags; nothing is looked up. gh writes differently when stdout is not a terminal, as here: `pr create`,
//! `issue create`, `release create` and `* comment` print the new thing's address, `pr merge` prints nothing, and
//! `pr checks` prints a tab-separated line for each check (name, state, elapsed, link).

use crate::{
    session::{Detail, Tool},
    shell_cmd::{self, Args},
};
use claude_code_parse::exit_code;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    PrCreate,
    PrMerge,
    PrChecks,
    Comment,
    IssueCreate,
    ReleaseCreate,
}

/// A command's own words.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub verb: Verb,
    /// The pull request or issue it names, when it is a number or an address.
    pub number: Option<u64>,
    /// What `--repo` says.
    pub repo: String,
    pub title: String,
    pub base: String,
    pub head: String,
    pub body: String,
    pub tag: String,
    /// A release's files.
    pub files: usize,
    /// A merge's way: "squashed", "merged" or "rebased".
    pub method: &'static str,
    pub auto: bool,
    pub delete_branch: bool,
    /// A release's `--latest`, `--draft` and `--prerelease`.
    pub chips: Vec<&'static str>,
}

/// The flags of each command that take the next word as their value (the rest are switches).
fn takes_value(verb: Verb) -> &'static [&'static str] {
    match verb {
        Verb::PrCreate => &["-R", "--repo", "-a", "--assignee", "--attach", "-B", "--base", "-b", "--body", "-F", "--body-file", "-H", "--head", "-l", "--label", "-m", "--milestone", "-p", "--project", "--recover", "-r", "--reviewer", "-T", "--template", "-t", "--title"],
        Verb::IssueCreate => &["-R", "--repo", "-a", "--assignee", "--attach", "--blocked-by", "--blocking", "-b", "--body", "-F", "--body-file", "-l", "--label", "-m", "--milestone", "--parent", "-p", "--project", "--recover", "-T", "--template", "-t", "--title", "--type"],
        Verb::ReleaseCreate => &["-R", "--repo", "--discussion-category", "-n", "--notes", "-F", "--notes-file", "--notes-start-tag", "--target", "-t", "--title"],
        Verb::PrMerge => &["-R", "--repo", "-A", "--author-email", "-b", "--body", "-F", "--body-file", "--match-head-commit", "-t", "--subject"],
        Verb::Comment => &["-R", "--repo", "--attach", "-b", "--body", "-F", "--body-file"],
        Verb::PrChecks => &["-R", "--repo", "-i", "--interval", "-q", "--jq", "--json", "-t", "--template"],
    }
}

/// The number in a pull request's or issue's address (`.../pull/7`, `.../issues/7`).
fn number_in(address: &str) -> Option<u64> {
    let path = address.split(['#', '?']).next().unwrap_or_default();
    let (_, number) = path.rsplit_once("/pull/").or_else(|| path.rsplit_once("/issues/"))?;
    number.split('/').next()?.parse().ok()
}

pub fn parse(command: &str) -> Option<Call> {
    if !command.contains("gh ") {
        return None;
    }
    let words = shell_cmd::single(command)?;
    let program = words.first()?.rsplit('/').next()?;
    let verb = match (program, words.get(1)?.as_str(), words.get(2)?.as_str()) {
        ("gh", "pr", "create") => Verb::PrCreate,
        ("gh", "pr", "merge") => Verb::PrMerge,
        ("gh", "pr", "checks") => Verb::PrChecks,
        ("gh", "pr" | "issue", "comment") => Verb::Comment,
        ("gh", "issue", "create") => Verb::IssueCreate,
        ("gh", "release", "create") => Verb::ReleaseCreate,
        _ => return None,
    };
    let args = Args::of(&words[3..], takes_value(verb));
    let named = args.positional.first().map(String::as_str).unwrap_or_default();
    let text = |names: &[&str]| args.value(names).unwrap_or_default().to_owned();
    let body_from_file = matches!(args.value(&["-F", "--body-file"]), Some("-"));
    let mut chips = Vec::new();
    for (names, chip) in [(&["--latest"][..], "Latest"), (&["-d", "--draft"], "Draft"), (&["-p", "--prerelease"], "Pre-release")] {
        if verb == Verb::ReleaseCreate && args.has(names) {
            chips.push(chip);
        }
    }
    Some(Call {
        verb,
        number: named.parse().ok().or_else(|| number_in(named)),
        repo: text(&["-R", "--repo"]),
        title: text(&["-t", "--title", "--subject"]),
        base: text(&["-B", "--base"]),
        head: text(&["-H", "--head"]),
        body: if body_from_file { shell_cmd::heredoc_of(&words).unwrap_or_default().to_owned() } else { text(&["-b", "--body"]) },
        tag: if verb == Verb::ReleaseCreate { named.to_owned() } else { String::new() },
        files: args.positional.len().saturating_sub(1),
        method: if args.has(&["-s", "--squash"]) {
            "squashed"
        } else if args.has(&["-r", "--rebase"]) {
            "rebased"
        } else if args.has(&["-m", "--merge"]) {
            "merged"
        } else {
            ""
        },
        auto: args.has(&["--auto"]),
        delete_branch: args.has(&["-d", "--delete-branch"]),
        chips,
    })
    .filter(|call| !(call.verb == Verb::PrMerge && args.has(&["--disable-auto"])))
}

/// What a pull request, issue or release's address says.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub url: String,
    /// `owner/repo`.
    pub repo: String,
    pub number: Option<u64>,
    pub tag: String,
    pub pull: bool,
}

/// The last address in `output` that names a pull request, an issue or a release.
pub fn link_in(output: &str) -> Option<Link> {
    output.split_whitespace().rev().find_map(|word| {
        let rest = word.strip_prefix("https://")?;
        let mut parts = rest.split(['#', '?']).next()?.split('/');
        let (_host, owner, repo, kind) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let (number, tag, pull) = match kind {
            "pull" => (parts.next()?.parse().ok(), String::new(), true),
            "issues" => (parts.next()?.parse().ok(), String::new(), false),
            "releases" if parts.next() == Some("tag") => (None, parts.collect::<Vec<_>>().join("/"), false),
            _ => return None,
        };
        Some(Link { url: word.to_owned(), repo: format!("{owner}/{repo}"), number, tag, pull })
    })
}

/// A check gh printed: its name, state (`pass`, `fail`, `pending`, `skipping`) and elapsed time, and its address.
#[derive(Clone, Debug, PartialEq)]
pub struct Check {
    pub name: String,
    pub state: String,
    pub elapsed: String,
    pub link: String,
}

fn checks_in(output: &str) -> Vec<Check> {
    output
        .lines()
        .filter_map(|line| {
            let mut cells = line.split('\t');
            let (name, state) = (cells.next()?, cells.next()?);
            matches!(state, "pass" | "fail" | "pending" | "skipping").then(|| {
                let elapsed = cells.next().unwrap_or_default().trim();
                Check { name: name.to_owned(), state: state.to_owned(), elapsed: if elapsed == "0" { String::new() } else { elapsed.to_owned() }, link: cells.next().unwrap_or_default().trim().to_owned() }
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Opened(Link),
    Filed(Link),
    Released(Link),
    Commented(Link),
    Merged,
    /// `--auto`: it merges once its checks pass.
    WillMerge,
    Checks(Vec<Check>),
    /// What gh said, and the pull request or issue it names when it names one.
    Failed { why: String, link: Option<Link> },
}

/// What a call came to: None while it runs, and for a result with nothing the card can say.
pub fn state_of(tool: &Tool, call: &Call) -> Option<State> {
    let (output, failed) = tool.output.as_ref()?;
    let body = match exit_code(output) {
        Some(_) => output.split_once('\n').map_or("", |(_, rest)| rest),
        None => output.as_str(),
    };
    let checks = (call.verb == Verb::PrChecks).then(|| checks_in(body)).filter(|checks| !checks.is_empty());
    if let Some(checks) = checks {
        return Some(State::Checks(checks));
    }
    if *failed {
        let why = body.lines().map(str::trim).find(|line| !line.is_empty() && !line.starts_with("Warning:")).unwrap_or("it failed").to_owned();
        return Some(State::Failed { why, link: link_in(body).filter(|link| link.pull) });
    }
    let link = link_in(body);
    match call.verb {
        Verb::PrMerge => Some(if call.auto { State::WillMerge } else { State::Merged }),
        Verb::PrChecks => None,
        Verb::PrCreate => link.filter(|link| link.pull).map(State::Opened),
        Verb::IssueCreate => link.filter(|link| !link.pull && link.number.is_some()).map(State::Filed),
        Verb::ReleaseCreate => link.filter(|link| !link.tag.is_empty()).map(State::Released),
        Verb::Comment => link.filter(|link| link.number.is_some()).map(State::Commented),
    }
}

/// The call a tool is, when it is a `gh` command the cards draw.
pub fn call_of(tool: &Tool) -> Option<Call> {
    match &tool.detail {
        Detail::Command(command) if crate::session::is_shell(&tool.name) => parse(command),
        _ => None,
    }
}

/// Whether a tool call is drawn as a card of its own: one of these commands, with its result.
pub fn is_card(tool: &Tool) -> bool {
    call_of(tool).is_some_and(|call| state_of(tool, &call).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issue_call::tests::bash;

    fn state(command: &str, output: &str, failed: bool) -> Option<State> {
        let tool = bash(command, Some((output, failed)));
        state_of(&tool, &call_of(&tool)?)
    }

    #[test]
    fn a_new_pull_request_is_its_printed_address_with_the_title_and_branches_from_the_flags() {
        let command = "gh pr create --base main --head retry-declined --title \"Retry declined payments once\" --body \"$(cat <<'EOF'\nA card declined once is retried.\nEOF\n)\"";
        let call = parse(command).unwrap();
        assert_eq!((call.title.as_str(), call.base.as_str(), call.head.as_str(), call.body.as_str()), ("Retry declined payments once", "main", "retry-declined", "A card declined once is retried."));
        let link = Link { url: "https://github.com/shop/api/pull/482".into(), repo: "shop/api".into(), number: Some(482), tag: String::new(), pull: true };
        // A warning line before the address is not the address.
        assert_eq!(state(command, "Warning: 1 uncommitted change\nhttps://github.com/shop/api/pull/482\n", false), Some(State::Opened(link)));
        assert_eq!(state(command, "", false), None);
    }

    #[test]
    fn a_failed_create_says_gh_s_first_line_and_names_the_pull_request_it_found() {
        let said = "Exit code 1\na pull request for branch \"retry\" into branch \"main\" already exists:\nhttps://github.com/shop/api/pull/480";
        match state("gh pr create --title x", said, true) {
            Some(State::Failed { why, link }) => {
                assert_eq!(why, "a pull request for branch \"retry\" into branch \"main\" already exists:");
                assert_eq!(link.and_then(|link| link.number), Some(480));
            }
            other => panic!("{other:?}"),
        }
        match state("gh pr merge 5 --squash", "Exit code 1\nGraphQL: Head branch was modified. Review and try the merge again. (mergePullRequest)", true) {
            Some(State::Failed { why, link: None }) => assert!(why.starts_with("GraphQL: Head branch")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn checks_are_the_tab_separated_lines_and_a_failing_run_is_still_a_result() {
        let table = "lint\tfail\t41s\thttps://example.com/a\t\nunit\tpass\t3m12s\thttps://example.com/b\t\nbuild\tpending\t0\thttps://example.com/c\t";
        for (output, failed) in [(table.to_owned(), false), (format!("Exit code 1\n{table}"), true)] {
            let Some(State::Checks(checks)) = state("gh pr checks 482 2>&1 | head", &output, failed) else { panic!("no checks") };
            assert_eq!(checks.iter().map(|check| check.state.as_str()).collect::<Vec<_>>(), ["fail", "pass", "pending"]);
            assert_eq!((checks[0].elapsed.as_str(), checks[2].elapsed.as_str()), ("41s", ""));
        }
        assert_eq!(parse("gh pr checks 482").unwrap().number, Some(482));
        assert!(matches!(state("gh pr checks 9", "Exit code 1\nno checks reported on the 'x' branch", true), Some(State::Failed { .. })));
    }

    #[test]
    fn a_merge_prints_nothing_so_the_flags_say_how_and_auto_merge_says_it_waits() {
        let call = parse("gh pr merge 482 --squash --delete-branch -R shop/api").unwrap();
        assert_eq!((call.number, call.method, call.delete_branch, call.repo.as_str()), (Some(482), "squashed", true, "shop/api"));
        assert_eq!(state("gh pr merge 482 --squash", "", false), Some(State::Merged));
        assert_eq!(state("gh pr merge 482 --auto --merge", "", false), Some(State::WillMerge));
        assert!(parse("gh pr merge 482 --disable-auto").is_none());
        assert!(parse("gh pr merge 482 --squash && git pull").is_none());
    }

    #[test]
    fn an_issue_a_release_and_a_comment_read_their_address_and_the_commands_words() {
        let issue = state("gh issue create --title \"Refunds time out\"", "https://github.com/shop/api/issues/511\n", false);
        assert!(matches!(issue, Some(State::Filed(link)) if link.number == Some(511) && link.repo == "shop/api"));
        let release = parse("gh release create v2.4.0 dist/a.zip dist/b.zip#Label -t \"Two\" --latest --notes-file n.md").unwrap();
        assert_eq!((release.tag.as_str(), release.files, release.chips.as_slice(), release.title.as_str()), ("v2.4.0", 2, ["Latest"].as_slice(), "Two"));
        let made = state("gh release create v2.4.0 a.zip", "https://github.com/shop/api/releases/tag/v2.4.0\n", false);
        assert!(matches!(made, Some(State::Released(link)) if link.tag == "v2.4.0"));
        let comment = "gh pr comment 478 --body-file - <<'EOF'\nThe cache key is only the pair.\nAdd the tenant.\nEOF";
        assert_eq!(parse(comment).unwrap().body, "The cache key is only the pair.\nAdd the tenant.");
        assert!(matches!(state(comment, "https://github.com/shop/api/pull/478#issuecomment-1\n", false), Some(State::Commented(link)) if link.number == Some(478)));
        // Commands the cards don't draw stay rows.
        assert!(parse("gh pr view 7 --json title").is_none());
        assert!(parse("gh pr create --title x | tee out").is_none());
    }
}

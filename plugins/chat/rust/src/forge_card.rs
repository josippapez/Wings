//! `gh` commands that open, merge, check or comment on a pull request, file an issue or cut a release, drawn as lines of an
//! actions card (`forge_call.rs` reads them). The title of a pull request a later call names (a merge, its checks) is the
//! one the chat saw when it opened it, and nothing is fetched.

use wings_plugin::{
    format::{plural, truncate},
    ui::{Node, badge, button, icon, muted, row, spinner, stack, text},
};

use crate::{
    chat::Chat,
    forge_call::{Link, State, Verb, call_of, state_of},
    session::{Row, Tool},
    view::{act_line, lead, open_mark},
};

/// Lucide's `git-pull-request`, `git-merge`, `circle-dot`, `tag`, `message-circle`, `circle-x` and `circle-check`, in 24-point boxes.
pub(crate) const PULL: [&str; 4] = ["M6 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 9v12", "M18 15a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M13 6h3a2 2 0 0 1 2 2v7"];
pub(crate) const MERGE: [&str; 3] = ["M18 9a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 3a3 3 0 1 0 0 6a3 3 0 1 0 0-6z", "M6 9v6a3 3 0 0 0 3 3h3"];
pub(crate) const ISSUE: [&str; 2] = ["M12 22a10 10 0 1 0 0-20a10 10 0 0 0 0 20", "M12 11a1 1 0 1 0 0 2a1 1 0 0 0 0-2z"];
const TAG: [&str; 2] = ["M12.586 2.586A2 2 0 0 0 11.172 2H4a2 2 0 0 0-2 2v7.172a2 2 0 0 0 .586 1.414l8.704 8.704a2.426 2.426 0 0 0 3.42 0l6.58-6.58a2.426 2.426 0 0 0 0-3.42z", "M7.5 7.5h.01"];
const COMMENT: [&str; 1] = ["M7.9 20A9 9 0 1 0 4 16.1L2 22Z"];
pub(crate) const CIRCLE_X: [&str; 3] = ["M12 22a10 10 0 1 0 0-20a10 10 0 0 0 0 20", "m15 9-6 6", "m9 9 6 6"];
pub(crate) const CIRCLE_CHECK: [&str; 2] = ["M12 22a10 10 0 1 0 0-20a10 10 0 0 0 0 20", "m9 12 2 2 4-4"];

/// The most of a comment a line quotes, and the most failing checks it names.
const QUOTED: usize = 240;
const NAMED: usize = 5;

/// What the chat saw of a pull request before the row at `at`: its address and, when its opening gave one, its title.
fn known_pull(c: &Chat, at: usize, number: u64) -> Option<(Link, String)> {
    c.session.rows_in(..at).rev().find_map(|(_, row)| {
        let Row::Call(tool) = row else { return None };
        let call = call_of(tool)?;
        match state_of(tool, &call)? {
            State::Opened(link) if link.number == Some(number) => Some((link, call.title)),
            _ => None,
        }
    })
}

fn open_button(label: &str, url: String, id: &str) -> Node {
    open_mark(label, &format!("{label} in the browser"), format!("forge-open-{id}"), move || crate::chat::open_link(&url))
}

fn reference(number: Option<u64>) -> Option<Node> {
    number.map(|number| text(format!("#{number}")).prop("mono", true).prop("size", "small").prop("tone", "muted"))
}

/// The head of a line: the mark in its tone, what happened, the number and title, the facts that matter, and Open.
fn head(mark: &'static [&'static str], tone: &str, said: &str, number: Option<u64>, title: &str, facts: Vec<Node>, open: Option<Node>) -> Node {
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(lead(icon(24, 2.0, mark).prop("size", 14).prop("tone", tone)))
        .child(muted(said))
        .maybe(reference(number))
        .child(stack().prop("grow", true).child(text(title).prop("weight", "medium").prop("truncate", true).prop("title", title)))
        .children(facts)
        .maybe(open)
}

fn small_muted(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small")
}

/// The line, for an actions card, of a `gh` call at `at` that `is_card`.
pub fn line_of(tool: &Tool, at: usize, c: &Chat) -> Node {
    let id = tool.id.as_str();
    let Some(call) = call_of(tool) else { return stack() };
    let Some(state) = state_of(tool, &call) else { return stack() };
    let earlier = call.number.and_then(|number| known_pull(c, at, number));
    let titled = if call.title.is_empty() { earlier.as_ref().map(|(_, title)| title.clone()).unwrap_or_default() } else { call.title.clone() };
    let line = match state {
        State::Opened(link) => {
            let ways = match (call.head.is_empty(), call.base.is_empty()) {
                (false, false) => format!("{} → {}", call.head, call.base),
                (true, false) => format!("→ {}", call.base),
                _ => String::new(),
            };
            let ways = (!ways.is_empty()).then(|| text(ways).prop("mono", true).prop("size", "small").prop("tone", "muted").prop("truncate", true));
            act_line(head(&PULL, "muted", "Opened", link.number, &titled, ways.into_iter().collect(), Some(open_button("Open", link.url.clone(), id))), None)
        }
        State::Filed(link) => act_line(head(&ISSUE, "muted", "Filed", link.number, &call.title, vec![small_muted(link.repo.as_str())], Some(open_button("Open", link.url.clone(), id))), None),
        State::Released(link) => {
            let mut facts = vec![small_muted(link.repo.as_str())];
            if call.files > 0 {
                facts.push(small_muted(format!("· {} attached", plural(call.files, "file"))));
            }
            facts.extend(call.chips.iter().map(|chip| badge(*chip, if *chip == "Latest" { Some("success") } else { None })));
            let named = text(link.tag.as_str()).prop("weight", "medium").prop("truncate", true).prop("title", link.tag.as_str());
            let line = row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(lead(icon(24, 2.0, &TAG).prop("size", 14).prop("tone", "muted")))
                .child(muted("Released"))
                .child(stack().prop("grow", true).child(named))
                .children(facts)
                .child(open_button("Open", link.url.clone(), id));
            act_line(line, None)
        }
        State::Commented(link) => {
            let said = call.body.lines().map(str::trim).find(|line| !line.is_empty()).map(|line| small_muted(truncate(line, QUOTED)).prop("truncate", true).prop("title", truncate(line, QUOTED * 4)));
            act_line(head(&COMMENT, "muted", if link.pull { "Commented on" } else { "Commented on issue" }, link.number, &titled, Vec::new(), Some(open_button("Open", link.url.clone(), id))), said)
        }
        State::Merged | State::WillMerge => {
            let will = state == State::WillMerge;
            let how = [
                if will { Some("merges when its checks pass") } else { Some(call.method).filter(|method| !method.is_empty()) },
                call.delete_branch.then_some("branch deleted"),
            ];
            let how: Vec<&str> = how.into_iter().flatten().collect();
            let facts = (!how.is_empty()).then(|| small_muted(how.join(" · ")));
            let open = earlier.as_ref().map(|(link, _)| open_button("Open", link.url.clone(), id));
            act_line(head(&MERGE, "muted", if will { "Set to merge" } else { "Merged" }, call.number, &titled, facts.into_iter().collect(), open), None)
        }
        State::Checks(checks) => {
            let count = |state: &str| checks.iter().filter(|check| check.state == state).count();
            let (failing, passed, running) = (count("fail"), count("pass"), count("pending"));
            let mut tally = Vec::new();
            if failing > 0 {
                tally.push(text(format!("{failing} failing")).prop("size", "small").prop("tone", "danger"));
            }
            if passed > 0 {
                tally.push(text(format!("{passed} passed")).prop("size", "small").prop("tone", "success"));
            }
            if running > 0 {
                // The tally is as of the run, so the mark stands for "these were still going".
                tally.push(row().prop("gap", "s").prop("align", "center").child(spinner()).child(text(format!("{running} running")).prop("size", "small").prop("tone", "warn")));
            }
            let open = checks.iter().find(|check| check.state == "fail" && !check.link.is_empty()).or_else(|| checks.iter().find(|check| !check.link.is_empty())).map(|check| open_button("Open checks", check.link.clone(), id));
            let (mark, tone) = if failing > 0 { (&CIRCLE_X[..], "danger") } else { (&CIRCLE_CHECK[..], if running > 0 { "muted" } else { "success" }) };
            // The failing checks by name, on one line.
            let named: Vec<&str> = checks.iter().filter(|check| check.state == "fail").map(|check| check.name.as_str()).collect();
            let more = named.len().saturating_sub(NAMED);
            let mut names = named.iter().take(NAMED).copied().collect::<Vec<_>>().join(" · ");
            if more > 0 {
                names.push_str(&format!(" · and {more} more"));
            }
            let failed = (!named.is_empty()).then(|| {
                row()
                    .prop("gap", "xs")
                    .prop("align", "center")
                    .child(text("✕").prop("size", "small").prop("tone", "danger"))
                    .child(stack().prop("grow", true).child(text(names.as_str()).prop("size", "small").prop("truncate", true).prop("title", names.as_str())))
            });
            act_line(head(mark, tone, "Checked", call.number, &titled, tally, open), failed)
        }
        State::Failed { why, link } => {
            let said = match call.verb {
                Verb::PrCreate => "Couldn't open a pull request",
                Verb::PrMerge => "Couldn't merge",
                Verb::PrChecks => "Couldn't read the checks",
                Verb::Comment => "Couldn't comment",
                Verb::IssueCreate => "Couldn't file the issue",
                Verb::ReleaseCreate => "Couldn't create the release",
            };
            let open = link.as_ref().map(|link| {
                let label = link.number.map_or("Open".to_owned(), |number| format!("Open #{number}"));
                button(label.as_str(), "outline", false, { let url = link.url.clone(); move || crate::chat::open_link(&url) }).prop("size", "sm").prop("title", "The pull request gh found").key(format!("forge-open-{id}"))
            });
            let line = row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(lead(text("✗").prop("tone", "danger")))
                .child(text(said).prop("tone", "danger"))
                .maybe(reference(call.number))
                .child(stack().prop("grow", true).child(small_muted(why.as_str()).prop("truncate", true).prop("title", why.as_str())))
                .maybe(open);
            act_line(line, None)
        }
    };
    line.key(format!("forge-{id}"))
}

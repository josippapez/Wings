//! Where the chat works, from the header's one button: a card floating under it. Its first group is the folder (shown
//! in the file manager), the editor it opens in, and the folder's project scripts, commands kept per folder that run in a
//! terminal beside the chat. The second is the branch (its row opens the list of `branch.rs`), its pull request with Merge,
//! and what the branch changed against the branch it will be merged into, which opens in the diff viewer. The rest of what the session holds (`view::card_sections`: background tasks, bookmarks, subagents...) is a group each, shown only
//! while it has something. The card scrolls inside itself when the page is short.

use std::cell::RefCell;

use wings_plugin::{
    format::{plural, truncate},
    git, host, task,
    ui::{self, Node, button, icon, icon_button, icons, muted, row, stack, text},
};

use crate::{
    chat,
    prefs::{self, Script},
};

/// Lucide's `folder`, in a 24-point box.
const FOLDER: [&str; 1] = ["M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z"];

/// A script's longest command, which a pane's shell takes on one line (`permissions.panes` caps all its arguments at 4 KB).
const COMMAND_MAX: usize = 1000;
/// Characters of a pull request's title the card shows: two lines of it.
const TITLE_SHOWN: usize = 64;

/// A script being added: what the form's two fields hold.
#[derive(Clone, Default)]
struct Draft {
    name: String,
    command: String,
}

/// What the branch changed against the branch it goes to, read when the card opens.
#[derive(Clone, Debug, PartialEq)]
struct Compare {
    /// The branch it is of, so a card for another one doesn't show it.
    branch: String,
    /// The target without its remote: "main".
    label: String,
    root: String,
    /// The commit the branch left the target at: the working tree is read against it.
    base: String,
    files: usize,
    added: usize,
    removed: usize,
}

#[derive(Default)]
struct State {
    draft: Option<Draft>,
    compare: Option<Compare>,
    /// The project scripts, read from the plugin's storage when the card opens and kept with each change.
    scripts: Option<prefs::ProjectScripts>,
    /// Counts the comparison's reads, so only the newest one shows when they overlap.
    reads: u32,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<T>(change: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|state| change(&mut state.borrow_mut()))
}

/// The header's button opens the card, and closes it again; it is lit while the card or the branch list is open. Every
/// chat keeps the card as you last left it.
pub fn toggle() {
    let open = !crate::branch::is_open() || make_room();
    show(open);
    drop(prefs::place_card().set(open));
}

/// Shuts the pane that keeps the open card away, if one does (`pane::hides_card`).
fn make_room() -> bool {
    chat::with(|c| {
        let hidden = crate::pane::hides_card(c);
        if hidden {
            c.pane = None;
        }
        hidden
    })
}

/// Opens the card, as a slash command that lists something does, and keeps it so for every chat.
pub fn open() {
    make_room();
    show(true);
    drop(prefs::place_card().set(true));
}

/// Opens or closes the card: as you left it when the chat opens, and as you open or close it in another chat.
pub fn show(open: bool) {
    if crate::branch::is_open() == open && !crate::branch::is_listing() {
        return;
    }
    with(|s| *s = State { reads: s.reads, ..State::default() });
    crate::branch::show(open);
    if open {
        read_compare();
    }
}

/// Reads the comparison again while the card is open, which it can be for a whole session: after the chat read its git
/// (a turn's edits, a switch), and when the pull request's target branch is known or changes.
pub fn refresh() {
    if crate::branch::is_open() && !crate::branch::is_listing() {
        read_compare();
    }
}

/// The header's button: an icon, with the card's contents in its tooltip.
pub fn header_button(c: &chat::Chat) -> Node {
    let open = crate::branch::is_open() && !crate::pane::hides_card(c);
    let variant = if open { "secondary" } else { "ghost" };
    // A background task running while the card is shut: a working dot after the icon, which the app turns itself.
    let running = !open && crate::tasks_view::background(c) > 0;
    Node::new("Button")
        .prop("variant", variant)
        .prop("size", "icon-sm")
        .prop("label", "Where this chat works")
        .prop("title", "Where this chat works: the folder, the editor, the branch, its pull request and the changes")
        .on("onClick", |_| toggle())
        .child(icon(24, 2.0, &icons::PANEL_RIGHT).prop("size", 16))
        .maybe(running.then(|| ui::dot().prop("state", "working").prop("title", "A background task is running")))
        .key("place")
}

/// The branch `branch` was made from, as git recorded it ("branch: Created from origin/develop"), on the remote: a worktree
/// Wings cuts from develop goes back to develop. None for one made from HEAD, or once git has dropped the record.
async fn made_from(root: &str, branch: &str) -> Option<String> {
    let log = git::ok(root, &["reflog", "--format=%gs", &format!("refs/heads/{branch}")]).await?;
    let from = log.lines().rev().find_map(|line| line.strip_prefix("branch: Created from "))?.trim();
    let from = from.strip_prefix("refs/remotes/").or_else(|| from.strip_prefix("refs/heads/")).unwrap_or(from);
    match from {
        "" | "HEAD" => None,
        _ if from.starts_with("origin/") => Some(from.to_owned()),
        _ => Some(format!("origin/{from}")),
    }
}

/// The target branch's commit that the branch left, from git: the branch an open pull request goes to (`base`, on any forge),
/// else the one the branch was made from, else the remote's default branch (`origin/HEAD`). None where there is none (no
/// remote), or the chat is on that branch.
async fn compare_of(cwd: &str, branch: &str, base: Option<String>) -> Option<Compare> {
    let root = git::repo_root(cwd).await?;
    let mut targets: Vec<String> = base.map(|base| format!("origin/{base}")).into_iter().collect();
    targets.extend(made_from(&root, branch).await);
    targets.extend(git::ok(&root, &["rev-parse", "--abbrev-ref", "origin/HEAD"]).await.filter(|head| !head.is_empty() && head != "origin/HEAD"));
    for target in targets {
        let label = target.split_once('/').map_or(target.as_str(), |(_, name)| name).to_owned();
        if label == branch {
            continue;
        }
        let Some(base) = git::ok(&root, &["merge-base", "HEAD", &target]).await.filter(|base| !base.is_empty()) else { continue };
        let changes = crate::uncommitted::read_against(cwd, Some(&base)).await?;
        let (added, removed) = changes.totals();
        return Some(Compare { branch: branch.to_owned(), label, root, base, files: changes.files.len(), added, removed });
    }
    None
}

/// Reads the comparison for the card, which shows its row when git has answered.
fn read_compare() {
    let Some((cwd, run, branch)) = chat::with(|c| Some((c.cwd.clone(), c.run, c.branch.clone()?))) else {
        return with(|s| s.compare = None);
    };
    let base = crate::pull::with(|p| match (&p.load, p.branch.as_deref() == Some(branch.as_str())) {
        (crate::pull::Load::Found(pr), true) if pr.state == crate::pull::State::Open => pr.base.clone(),
        _ => None,
    });
    let read = with(|s| {
        s.reads += 1;
        s.reads
    });
    task::spawn(async move {
        let found = compare_of(&cwd, &branch, base).await;
        if chat::with(|c| c.run) == run {
            with(|s| {
                if s.reads == read {
                    s.compare = found;
                }
            });
        }
    });
}

/// A row of the card: its icon, what it says, and muted words at its end, which a click acts on.
fn place_row(glyph: &[&str], said: Node, end: Option<Node>, on_click: impl Fn() + 'static) -> Node {
    let parts = [Some(icon(24, 2.0, glyph).prop("size", 14).prop("tone", "muted")), Some(said.prop("grow", true)), end];
    ui::list_button(parts.into_iter().flatten(), on_click)
}

fn row_words(said: &str) -> Node {
    text(said).prop("size", "small").prop("truncate", true)
}

fn end_words(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small").prop("truncate", true)
}

/// A pull request's status under its title: wraps onto a second line beside Merge, as the title does, so none of it is cut.
fn status_words(said: String, tone: &str) -> Node {
    muted(said).prop("size", "small").prop("clamp", true).prop("tone", tone)
}

fn chevron() -> Node {
    icon(24, 2.0, &icons::CHEVRON_DOWN).prop("size", 12).prop("tone", "muted")
}

/// The folder's name, muted, with the path in its tooltip, and a button at the row's end that shows the folder.
fn folder_row(c: &chat::Chat) -> Node {
    let name = if c.folder.is_empty() { c.cwd.as_str() } else { c.folder.as_str() };
    let shown = c.cwd.clone();
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(icon(24, 2.0, &FOLDER).prop("size", 14).prop("tone", "muted").prop("title", c.cwd.as_str()))
        .child(end_words(name).prop("grow", true).prop("title", c.cwd.as_str()))
        .child(icon_button("Show the folder in the file manager", &icons::FOLDER_OPEN, move || drop(host::reveal_file(&shown))))
        .key("place-folder")
}

/// "Open in <the chosen editor>", and a chevron that lists the others.
fn editor_row(c: &chat::Chat) -> Option<Node> {
    let editor = crate::open_in::chosen()?;
    let folder = c.cwd.clone();
    let open = place_row(&crate::open_in::CODE, row_words(&format!("Open in {}", editor.name)), None, move || drop(host::open_in_editor(&folder, Some(&editor.id)))).prop("grow", true);
    let others = crate::open_in::other_items(c);
    let pick = (!others.is_empty()).then(|| {
        let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").prop("label", "Open in another editor").prop("title", "Open in another editor").child(chevron());
        ui::menu(trigger, others, true)
    });
    Some(row().prop("gap", "xs").prop("align", "center").child(open).maybe(pick).key("place-editor"))
}

/// Whether a script is worth keeping: it has a command a pane's shell takes on one line, which doesn't read as an option.
fn valid(command: &str) -> bool {
    !command.is_empty() && command.len() <= COMMAND_MAX && !command.starts_with('-') && !command.chars().any(char::is_control)
}

/// Runs `script` in a terminal beside the chat, in its folder. The pane's own shell runs `sh -c`, so the pane stays open when
/// the command ends.
fn run_script(script: &Script) {
    let cwd = chat::with(|c| c.cwd.clone());
    let command = script.command.clone();
    task::spawn(async move {
        let args = [command.as_str()];
        drop(host::OpenPane::new().command("sh -c", &args).cwd(&cwd).placement("beside").open().await);
    });
}

/// Changes the scripts of every folder with `change`, and keeps the result in the plugin's storage.
fn edit_scripts(change: impl FnOnce(&mut prefs::ProjectScripts)) {
    let setting = prefs::project_scripts();
    let mut all = with(|s| s.scripts.take()).unwrap_or_else(|| setting.get());
    change(&mut all);
    drop(setting.set(all.clone()));
    with(|s| s.scripts = Some(all));
}

fn remove_script(folder: &str, at: usize) {
    edit_scripts(|all| {
        if let Some(list) = all.get_mut(folder) {
            if at < list.len() {
                list.remove(at);
            }
            if list.is_empty() {
                all.remove(folder);
            }
        }
    });
}

fn save_draft() {
    let Some(draft) = with(|s| s.draft.clone()) else { return };
    let command = draft.command.trim().to_owned();
    if !valid(&command) {
        return;
    }
    let name = Some(draft.name.trim()).filter(|name| !name.is_empty()).map_or_else(|| truncate(&command, 40), str::to_owned);
    let folder = chat::with(|c| c.cwd.clone());
    edit_scripts(|all| all.entry(folder).or_default().push(Script { name, command }));
    with(|s| s.draft = None);
}

/// The saved scripts, each a row that runs it with a button that removes it, then the row (or the form) that adds one.
fn script_rows(c: &chat::Chat) -> Vec<Node> {
    // A script runs through `sh`, which a stock Windows doesn't have.
    if wings_plugin::paths::is_windows(&c.cwd) {
        return vec![muted("Project scripts don't run on Windows yet.").prop("size", "small").key("place-script-none")];
    }
    let saved = with(|s| s.scripts.get_or_insert_with(|| prefs::project_scripts().get()).get(&c.cwd).cloned()).unwrap_or_default();
    let mut rows: Vec<Node> = saved
        .into_iter()
        .enumerate()
        .map(|(at, script)| {
            let folder = c.cwd.clone();
            let title = format!("Run `{}` in a terminal beside the chat", script.command);
            let name = script.name.clone();
            let run = place_row(&icons::PLAY, row_words(&name), None, move || run_script(&script)).prop("title", title.as_str()).prop("grow", true);
            row()
                .prop("gap", "xs")
                .prop("align", "center")
                .child(run)
                .child(icon_button("Remove the script", &icons::CLOSE, move || remove_script(&folder, at)))
                .key(format!("place-script-{at}"))
        })
        .collect();
    rows.push(match with(|s| s.draft.clone()) {
        None => place_row(&icons::PLUS, row_words("Add project script"), None, || with(|s| s.draft = Some(Draft::default())))
            .prop("title", "Save a command for this folder, to run in a terminal beside the chat")
            .key("place-script-add"),
        Some(draft) => script_form(&draft),
    });
    rows
}

/// The two fields and Save and Cancel, in the card where the add row was.
fn script_form(draft: &Draft) -> Node {
    let name = ui::text_input("Name", &draft.name, |text| with(|s| s.draft.as_mut().map(|draft| draft.name = text).unwrap_or_default())).prop("placeholder", "Name, like Test").prop("maxLength", 100).prop("autoFocus", true);
    let command = ui::text_input("Command", &draft.command, |text| with(|s| s.draft.as_mut().map(|draft| draft.command = text).unwrap_or_default()))
        .prop("placeholder", "Command, like pnpm test")
        .prop("maxLength", COMMAND_MAX)
        .prop("submitOnEnter", true)
        .on("onKeyDown", |event| {
            if event["key"].as_str() == Some("Enter") {
                save_draft();
            }
        });
    let ready = valid(draft.command.trim());
    let actions = row()
        .prop("gap", "s")
        .prop("align", "center")
        .child(stack().prop("grow", true))
        .child(button("Cancel", "ghost", false, || with(|s| s.draft = None)).prop("size", "sm"))
        .child(button("Save", "default", false, save_draft).prop("size", "sm").prop("disabled", !ready));
    stack().prop("gap", "s").child(name).child(command).child(actions).key("place-script-form")
}

/// The branch with a chevron: a click opens the list of branches, which waits while Claude works.
fn branch_row(c: &chat::Chat, branch: &str) -> Node {
    let working = c.session.working;
    place_row(&crate::branch::BRANCH, row_words(branch), Some(chevron()), crate::branch::list_branches)
        .prop("disabled", working)
        .prop("title", if working { "Claude is working on a turn: switch branch when it is done" } else { "Switch branch" })
        .key("place-branch")
}

/// What the row says under the title and in what tone: the number, then what the pull request is. Open, its review and its
/// checks (red while one failed, green only when checks passed: "No checks" in green read as a pass) and "auto-merge" when
/// GitHub merges it by itself.
fn pr_status(pr: &crate::pull::Pr) -> (String, &'static str) {
    use crate::pull::State;
    match (pr.state, pr.draft) {
        (State::Merged, _) => (format!("{} · Merged", pr.reference), "muted"),
        (State::Closed, _) => (format!("{} · Closed", pr.reference), "danger"),
        (State::Open, draft) => {
            let (passed, failed, running, queued) = pr.checks;
            let tone = if failed > 0 { "danger" } else if running + queued > 0 || passed == 0 { "muted" } else { "success" };
            let mut said = vec![pr.reference.clone()];
            said.extend(draft.then(|| "Draft".to_owned()));
            said.extend(Some(pr.review.clone()).filter(|review| !review.is_empty()));
            said.push(crate::pull::checks_text(pr.checks));
            said.extend((pr.github && pr.auto).then(|| "auto-merge on".to_owned()));
            (said.join(" · "), tone)
        }
    }
}

/// The "…" menu of the pull request's row: what the row doesn't show, as the side panel's section offered it. Open in the
/// browser always; while it is open, auto-merge, Fix CI while a check failed, and Address review comments.
fn pull_menu(c: &chat::Chat, pr: &crate::pull::Pr, working: bool, asking: bool) -> Node {
    use crate::{pull, view::menu_item};
    let url = pr.url.clone();
    let mut items = vec![menu_item("View in the browser", move || host::open_url(&url)).prop("title", "Open it in the browser")];
    if pr.state == pull::State::Open {
        if pr.github && pr.auto {
            items.push(menu_item("Cancel auto-merge", pull::cancel_auto).prop("disabled", working).prop("title", "GitHub won't merge it by itself any more"));
        } else if pr.github && !pr.draft && !pr.mergeable {
            items.push(menu_item("Merge when ready", pull::arm_auto).prop("disabled", working).prop("title", "Have GitHub merge it by itself once its checks and reviews allow"));
        }
        let no_claude = c.input.is_none() || asking;
        if pr.checks.1 > 0 {
            items.push(menu_item("Fix CI", pull::fix_ci).prop("disabled", no_claude).prop("title", "Send Claude the failed checks and the ends of their logs to fix"));
        }
        items.push(menu_item("Address review comments", pull::address_review).prop("disabled", no_claude).prop("title", "Send Claude the open review comments to answer in code"));
    }
    let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").prop("label", "More about the pull request").prop("title", "More about the pull request").child(icon(24, 2.0, &icons::ELLIPSIS).prop("size", 14));
    ui::menu(trigger, items, true)
}

/// The branch's pull request: its title over two lines, its number and state muted under it, Merge while GitHub would merge
/// it and a "…" menu with the rest of what can be done to it; or a row that has Claude make one.
fn pull_row(c: &chat::Chat) -> Option<Node> {
    let branch = c.branch.as_deref()?;
    let (found, auto, asking, failed) = crate::pull::with(|p| {
        let same = p.branch.as_deref() == Some(branch);
        let pr = match (&p.load, same) {
            (crate::pull::Load::Found(pr), true) => Some(pr.clone()),
            _ => None,
        };
        let failed = match (&p.load, same) {
            (crate::pull::Load::Failed(why), true) => Some(why.clone()),
            _ => None,
        };
        (pr, p.auto.clone(), p.asking, failed)
    });
    if let Some(why) = failed {
        return Some(muted(why).prop("size", "small").prop("tone", "danger").key("place-pr-failed"));
    }
    let Some(pr) = found else {
        let create = place_row(&crate::pull_view::PR_ICON, row_words("Create PR"), Some(chevron()), crate::pull::create).prop("disabled", c.input.is_none());
        return crate::pull::can_create(c).then(|| create.prop("title", "Ask Claude to push the branch and open a pull request for it").key("place-create-pr"));
    };
    let open = pr.url.clone();
    let (said, tone) = pr_status(&pr);
    // Which checks are still to finish, so "1 queued" says which, in the tooltip.
    let now = host::now();
    let pending: Vec<String> = if pr.state == crate::pull::State::Open { pr.pending.iter().map(|check| crate::pull::pending_text(check, now)).collect() } else { Vec::new() };
    let words = stack()
        .prop("gap", "none")
        .child(text(truncate(&pr.title, TITLE_SHOWN)).prop("size", "small").prop("clamp", true).prop("title", pr.title.as_str()))
        .child(if pending.is_empty() { status_words(said, tone) } else { status_words(said, tone).prop("title", pending.join("\n")) });
    let head = place_row(&crate::pull_view::PR_ICON, words, None, move || crate::chat::open_in_plugin_or_browser(&open)).prop("title", pr.title.as_str());
    let merge = (pr.state == crate::pull::State::Open && pr.github && pr.mergeable)
        .then(|| button("Merge", "outline", false, crate::pull::ask_merge).prop("size", "sm").prop("title", "Merge it on GitHub, after you confirm"));
    // What the last auto-merge try said when it failed.
    let auto_failed = match &auto {
        crate::pull::Auto::Failed(why) => Some(muted(why.as_str()).prop("size", "small").prop("tone", "danger").key("place-pr-auto-failed")),
        _ => None,
    };
    let line = row().prop("gap", "xs").prop("align", "center").child(stack().prop("grow", true).child(head)).maybe(merge).child(pull_menu(c, &pr, auto == crate::pull::Auto::Running, asking));
    Some(stack().prop("gap", "xs").child(line).maybe(auto_failed).key("place-pr"))
}

/// What the branch changed: against its target when git found one ("Changes vs main", opened in the diff viewer), else the
/// uncommitted changes.
fn changes_row(c: &chat::Chat) -> Option<Node> {
    let counts = |added, removed| row().prop("gap", "xs").child(crate::edits_view::counts(added, removed));
    let compared = with(|s| s.compare.clone()).filter(|compare| c.branch.as_deref() == Some(compare.branch.as_str()));
    if let Some(compare) = compared {
        let title = format!("Changes vs {}", compare.label);
        let shown = title.clone();
        let (root, base) = (compare.root.clone(), compare.base.clone());
        return Some(
            place_row(&crate::pane::DIFF, row_words(&title), Some(counts(compare.added, compare.removed)), move || chat::review_against(shown.clone(), root.clone(), base.clone()))
                .prop("title", format!("{} changed against {}, in the diff viewer", plural(compare.files, "file"), compare.label).as_str())
                .key("place-changes"),
        );
    }
    chat::changes(c).map(|total| {
        // Outside a git repo, what Claude changed outside the folder isn't the folder's changes: it is counted apart.
        let elsewhere = (total.elsewhere > 0).then(|| end_words(format!("+{} elsewhere", total.elsewhere)));
        let end = row().prop("gap", "s").maybe(elsewhere).child(counts(total.added, total.removed));
        place_row(&crate::pane::DIFF, row_words(&plural(total.files, "changed file")), Some(end), chat::review_changes)
            .prop("title", "Open the uncommitted changes in the diff viewer")
            .key("place-changes")
    })
}

/// The card of where the chat works, under the header while it is open.
pub fn card(c: &chat::Chat) -> Node {
    let mut folder: Vec<Node> = vec![folder_row(c)];
    folder.extend(editor_row(c));
    folder.extend(script_rows(c));
    let branch: Vec<Node> = c.branch.as_deref().map(|branch| branch_row(c, branch)).into_iter().chain(pull_row(c)).chain(changes_row(c)).collect();
    let mut groups = vec![Some(stack().prop("gap", "xs").children(folder).key("place-folder-group")), (!branch.is_empty()).then(|| stack().prop("gap", "xs").children(branch).key("place-branch-group"))];
    // Under them what the session holds, each group only while it has something: blocked calls, bookmarks, the plan, background
    // and scheduled tasks, added folders, mentioned pull requests and files, plugins' panes and subagents.
    groups.extend(crate::view::card_sections(c).into_iter().map(Some));
    // Taller than the room under the header, the card keeps its edge and its groups scroll inside it.
    ui::rows_card(groups.into_iter().flatten()).prop("scroll", true).key("place")
}

#[cfg(test)]
mod tests;

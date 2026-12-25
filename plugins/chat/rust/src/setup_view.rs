//! The dialogs `/hooks`, `/memory` and `/permissions` open over the chat, as Claude Code's own screens list them: the
//! hooks by event, the instruction files Claude Code reads with the room each takes and the memories it saved, and the
//! permission rules by allow, ask and deny with the mode a session starts in. A hook or a rule in one of your settings
//! files has a Remove button, the permissions dialog adds a rule, and the memory dialog turns auto memory on or off.
//! Each change first asks, in place of what it changes, with what it writes and to which file, and is made by the click
//! that confirms it. A file opens in your editor from its Open button, which Wings allows for Claude Code's own files; its
//! path can be copied instead, and a folder's only is. A `CLAUDE.md` or `CLAUDE.local.md` has an Edit button that opens it in
//! a text box in place of the lists (`instructions.rs` holds its state): Save writes it through the host's `writeTextFile`
//! after reading the file again to be sure it didn't change meanwhile, and Draft for me sends Claude a message to write or
//! improve it.

use wings_plugin::paths;
use wings_plugin::{
    format::{ago, tokens},
    host, task,
    ui::{Node, actions, badge, button, card, chips, confirm as asks, dialog as panel, empty, heading, icon_button, icons, loading, muted, notice, row, search_field, select, stack, text, text_input, textarea, title},
};

use crate::{
    chat::{self, Chat},
    instructions::{self, Editor},
    plugins_view::Budget,
    setup::{self, Edit, FILES, File, Hook, Hooks, Memory, Rule, RuleForm, Setup, Which, mode_name, place, source_label, source_path},
};

const WIDTH: u32 = 640;
/// The width of the column the permissions list names each rule's source in.
const SOURCE_WIDTH: u32 = 120;
/// The width of the column the hooks list names each hook's source in.
const HOOK_SOURCE_WIDTH: u32 = 112;
/// The columns of the buttons a row ends in, which every row keeps whether it has the button or not, so what is left of
/// them lines up.
const OPEN_WIDTH: u32 = 56;
const REMOVE_WIDTH: u32 = 72;
/// The most saved memories listed: Claude Code lists up to 200.
const SAVED_SHOWN: usize = 30;
/// How long after a change the dialog reads its list again: Claude Code took 1.05 s to list a rule an edit command wrote.
const RELIST_MS: u32 = 1_500;

pub fn dialog(c: &Chat) -> Option<Node> {
    let setup = &c.session.setup;
    Some(match setup.open? {
        Which::Hooks => hooks_dialog(setup, &c.cwd),
        Which::Memory => match &setup.editor {
            Some(editor) => editor_dialog(editor, c.input.is_some()),
            None => memory_dialog(setup),
        },
        Which::Permissions => permissions_dialog(setup),
    })
}

fn small(said: impl Into<String>) -> Node {
    muted(said).prop("size", "small")
}

/// A refused read says why, and one not answered yet loads.
fn filled<T>(answer: &Option<Result<T, String>>, body: impl FnOnce(&T) -> Node) -> Node {
    match answer {
        None => loading(),
        Some(Err(why)) => notice("danger", why.as_str()),
        Some(Ok(answer)) => body(answer),
    }
}

/// A column `width` points wide with `node` at its right, or only the room when a row has none.
fn column(width: u32, node: Option<Node>) -> Node {
    stack().prop("width", width).child(row().prop("justify", "end").maybe(node))
}

fn notices(list: &[(&'static str, String)]) -> impl Iterator<Item = Node> {
    list.iter().map(|(tone, said)| notice(tone, said.as_str()))
}

/// The card that asks before `edit` is made, in place of what it changes: what it adds, removes or sets as it is
/// written, the settings file it writes, and the button that makes it. An allow rule says what allowing means.
fn asking(setup: &Setup, edit: &Edit) -> Node {
    let (question, what, place) = edit.shown(setup.user_dir.as_deref());
    let allows = matches!(edit, Edit::AddRule { behavior, .. } if behavior == "allow");
    let body = [
        Some(text(what.as_str()).prop("mono", true).prop("size", "small")),
        Some(small(place)),
        allows.then(|| notice("warn", "Claude will do what this rule matches without asking you, in every session that reads this file.")),
    ];
    let variant = if matches!(edit, Edit::RemoveRule { .. } | Edit::RemoveHook { .. }) { "destructive" } else { "default" };
    let buttons = actions(Some(button("Cancel", "ghost", false, cancel).prop("disabled", setup.saving)), [button(edit.verb(), variant, setup.saving, confirm)]);
    asks(question, body.into_iter().flatten(), [buttons])
}

/// The button that asks to remove a hook or a rule from the settings file it is in.
fn remove_button(edit: Edit, from: &str) -> Node {
    button("Remove", "outline", false, move || ask(edit.clone())).prop("size", "sm").prop("title", format!("Removes it from {from}, once you confirm"))
}

fn hooks_dialog(setup: &Setup, cwd: &str) -> Node {
    panel("Hooks", WIDTH, close)
        .children(notices(&setup.outcome))
        .child(filled(&setup.hooks, |hooks| hooks_body(setup, hooks, cwd)))
        .child(small("Remove takes a hook out of the settings file it is in. To add or change one, edit that file, or ask Claude."))
}

fn hooks_body(setup: &Setup, hooks: &Hooks, cwd: &str) -> Node {
    let body = stack().prop("gap", "l").children(notices(&hooks.notices));
    if hooks.hooks.is_empty() {
        return body.child(empty("No hooks", "Claude Code runs no hooks of yours here."));
    }
    let mut budget = Budget::default();
    let events = hooks.events.iter().filter_map(|(event, summary)| {
        let rows: Vec<Node> = hooks.hooks.iter().enumerate().filter(|(_, hook)| hook.event == *event).filter_map(|(at, hook)| budget.take(hook_row(setup, at, hook, cwd))).collect();
        let head = row().prop("gap", "s").prop("align", "baseline").child(heading(3, event.as_str())).child(small(summary.as_str()));
        (!rows.is_empty()).then(|| stack().prop("gap", "s").child(head).children(rows))
    });
    let body = body.children(events.collect::<Vec<_>>());
    body.maybe((budget.left > 0).then(|| small(format!("{} more", budget.left))))
}

/// A hook: what it runs for, what it runs, whether it is kept from running, where it is set, and Remove when it is in one
/// of your settings files.
fn hook_row(setup: &Setup, at: usize, hook: &Hook, cwd: &str) -> Node {
    let remove = Edit::remove_hook(hook);
    if let Some(edit) = remove.as_ref().filter(|edit| setup.pending.as_ref() == Some(*edit)) {
        return asking(setup, edit).key(format!("hook-{at}"));
    }
    let matcher = (!hook.matcher.is_empty()).then(|| badge(hook.matcher.as_str(), None).prop("title", "What it runs for"));
    let what = text(hook.text.as_str()).prop("mono", true).prop("size", "small").prop("truncate", true).prop("grow", true).prop("title", hook.text.as_str());
    // A command is what most are, so only the others say what they are.
    let kind = (hook.kind != "Command" && !hook.kind.is_empty()).then(|| small(hook.kind.as_str()));
    let off = hook.off.then(|| badge("Off", Some("warn")).prop("title", "It doesn't run in this session"));
    let from = small(hook.from.as_str()).prop("title", setup.where_set(&hook.from_detail));
    // Your user settings are named `~/.claude/...` until Claude Code has said which account's folder they are in; a project's
    // are in the project.
    let file = hook.stored.as_ref().and_then(|(source, ..)| source_path(source, setup.user_dir.as_deref())).and_then(|file| match file.strip_prefix(".claude/") {
        Some(rest) => Some(paths::join(cwd, &format!(".claude/{rest}"))),
        None => paths::is_absolute(&file).then_some(file),
    });
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .key(format!("hook-{at}"))
        .maybe(matcher)
        .maybe(kind)
        .child(what)
        .maybe(off)
        // One width for every row, so the sources form a column.
        .child(stack().prop("width", HOOK_SOURCE_WIDTH).child(from.prop("truncate", true)))
        .child(column(OPEN_WIDTH, file.map(|file| open_button(&file))))
        .child(column(REMOVE_WIDTH, remove.map(|edit| remove_button(edit, hook.from.as_str()))))
}

fn memory_dialog(setup: &Setup) -> Node {
    panel("Memory", WIDTH, close)
        .children(notices(&setup.outcome))
        .child(filled(&setup.memory, |memory| memory_body(setup, memory)))
        .child(small("Open a file in your editor, or copy its path."))
}

fn memory_body(setup: &Setup, memory: &Memory) -> Node {
    let files = memory.files.iter().map(|file| file_row(setup, file));
    let now = host::now();
    let shown = memory.saved.iter().take(SAVED_SHOWN).map(|saved| {
        let size = setup.size(&saved.path).map(|size| format!("{} tokens", tokens(size as f64)));
        let when = (saved.modified > 0.0).then(|| ago(saved.modified, now));
        let facts: Vec<String> = [saved.kind.clone(), size, when].into_iter().flatten().collect();
        let about = saved.description.as_deref().unwrap_or_default();
        path_row(setup, &saved.path, saved.name.as_str(), about, facts.join(" · "), 0, true)
    });
    let more = (memory.saved.len() > SAVED_SHOWN).then(|| small(format!("{} more in the folder", memory.saved.len() - SAVED_SHOWN)));
    let folders = memory.folders.iter().map(|folder| path_row(setup, &folder.path, folder.label.as_str(), "", String::new(), 0, false));
    let dream = memory.dream.as_ref().map(|(status, on)| switch_line(setup, format!("Auto dream is {status}."), "autoDreamEnabled", *on));
    let auto = stack()
        .prop("gap", "s")
        .child(heading(3, "Auto memory"))
        .child(switch_line(setup, format!("Auto memory is {}.", memory.auto), "autoMemoryEnabled", memory.auto_toggle))
        .maybe(dream)
        .children(folders)
        .children(shown)
        .maybe(more);
    stack()
        .prop("gap", "l")
        .child(stack().prop("gap", "s").child(heading(3, "Instruction files")).children(files))
        .child(auto)
}

/// What Claude Code says of a memory setting, with the button that turns it on or off when Claude Code says it may
/// change (`on` is then whether it is on).
fn switch_line(setup: &Setup, said: String, setting: &'static str, on: Option<bool>) -> Node {
    let edit = on.map(|on| Edit::Memory { setting, on: !on });
    if let Some(edit) = edit.as_ref().filter(|edit| setup.pending.as_ref() == Some(*edit)) {
        return asking(setup, edit);
    }
    let switch = edit.map(|edit| {
        let label = edit.verb();
        button(label, "outline", false, move || ask(edit.clone())).prop("size", "sm").prop("title", "Changes your user settings, once you confirm")
    });
    row().prop("gap", "s").prop("align", "center").child(small(said).prop("grow", true)).maybe(switch)
}

/// An instruction file: its name, where it is and the room it takes in the context, or that it isn't made yet.
fn file_row(setup: &Setup, file: &File) -> Node {
    let size = match (file.exists, setup.size(&file.path)) {
        (false, _) => "Not made yet".to_owned(),
        (true, Some(size)) => format!("{} tokens", tokens(size as f64)),
        (true, None) => String::new(),
    };
    path_row(setup, &file.path, file.label.as_str(), file.description.as_str(), size, file.depth, file.exists)
}

/// The longest a row's title is drawn, in characters, before its middle is left out.
const TITLE_CHARS: usize = 44;
/// The width of the slot each of a row's icon buttons keeps, so a row without one still lines up with the rest.
const ICON_SLOT: u32 = 28;

/// A path or name for a title: kept whole when it is short, else its first part, an ellipsis and as many of its last
/// parts as fit, so the file's name always shows.
fn short_title(name: &str) -> String {
    // A Windows path is cut as one with `/`, and written back as it came.
    if paths::is_windows(name) && name.contains('\\') {
        return short_title(&paths::slashed(name)).replace('/', "\\");
    }
    if name.chars().count() <= TITLE_CHARS {
        return name.to_owned();
    }
    let parts: Vec<&str> = name.split('/').collect();
    let Some((last, dirs)) = parts.split_last().filter(|(_, dirs)| !dirs.is_empty()) else {
        let keep: String = name.chars().take(TITLE_CHARS - 1).collect();
        return format!("{keep}…");
    };
    // `~/` or `/` stays in front, as it says where the path starts.
    let head = if dirs[0].is_empty() || dirs[0] == "~" { format!("{}/", dirs[0]) } else { String::new() };
    let mut tail = (*last).to_owned();
    for dir in dirs.iter().skip(1).rev() {
        let longer = format!("{dir}/{tail}");
        if head.chars().count() + 2 + longer.chars().count() > TITLE_CHARS {
            break;
        }
        tail = longer;
    }
    format!("{head}…/{tail}")
}

/// A file or folder by its name (a long path cut in the middle) over a line with what it is, the fact about it and its
/// buttons at the end: edit (an instruction file), open (a file that is there) and copy the path. The path itself is the
/// name's tooltip and what Copy path copies.
fn path_row(setup: &Setup, path: &str, name: &str, about: &str, fact: String, depth: usize, openable: bool) -> Node {
    let facts = row()
        .prop("gap", "s")
        .prop("align", "baseline")
        .maybe((!about.is_empty()).then(|| small(about).prop("truncate", true).prop("grow", true).prop("title", about)))
        .maybe((!fact.is_empty()).then(|| small(fact.clone()).prop("shrink", "last")));
    let tip = if name == path { path.to_owned() } else { format!("{name}\n{path}") };
    let head = title(short_title(name)).prop("truncate", true).prop("title", tip);
    let copied = setup.copied.as_deref() == Some(path);
    let owned = path.to_owned();
    let copy_button = if copied { icon_button("Copied", &icons::CHECK, || {}) } else { icon_button("Copy path", &icons::COPY, move || copy(&owned)).tooltip(&format!("Copies the path, to open it in {}", paths::file_manager(path))) };
    let slot = |node: Option<Node>| stack().prop("width", ICON_SLOT).child(row().prop("justify", "center").maybe(node));
    row()
        .prop("gap", "s")
        .prop("align", "center")
        .key(path)
        .maybe((depth > 0).then(|| stack().prop("width", 20 * depth as u32)))
        .child(stack().prop("grow", true).prop("gap", "xs").child(head).child(facts))
        .child(slot(instructions::editable(path).then(|| edit_button(path, name, openable))))
        .child(slot(openable.then(|| open_icon(path))))
        .child(slot(Some(copy_button)))
}

/// The button that edits the instruction file at `path` in the dialog, or makes it when it isn't there yet.
fn edit_button(path: &str, name: &str, exists: bool) -> Node {
    let (owned, label) = (path.to_owned(), name.to_owned());
    icon_button(if exists { "Edit" } else { "Create" }, &icons::PENCIL, move || open_editor(&owned, &label)).tooltip(&format!("{} {path} here", if exists { "Edit" } else { "Write" }))
}

/// The text box that edits an instruction file, in place of the memory dialog's lists: the file, what went wrong or
/// right, the text, and Save, Draft for me and the way back. `claude_runs` is whether Claude Code runs, which Draft for me needs.
fn editor_dialog(editor: &Editor, claude_runs: bool) -> Node {
    let body = if editor.reading {
        loading()
    } else {
        let note = editor.notice.as_ref().map(|(tone, said)| notice(tone, said.as_str()));
        let reload = editor.changed.then(|| button("Reload", "outline", false, instructions_reload).prop("size", "sm"));
        let field = textarea("File text", &editor.text, 18, instructions_typed).prop("variant", "bare").prop("maxRows", 24).prop("placeholder", "Write what Claude should know about this project").prop("autoFocus", true);
        let field = card().child(field);
        let dirty = editor.dirty();
        let back = button(if dirty { "Discard changes" } else { "Back" }, "ghost", false, instructions_close).prop("disabled", editor.saving);
        let draft = button("Draft for me", "outline", false, instructions_draft)
            .prop("disabled", !claude_runs || dirty || editor.saving)
            .prop("title", if dirty { "Save your changes first: Claude works on the file as it is saved" } else { "Ask Claude to write this file, or improve it, in the chat" });
        let save = button(if editor.saving { "Saving…" } else { "Save" }, "default", editor.saving, instructions_save).prop("disabled", !dirty || editor.saving);
        stack().prop("gap", "l").maybe(note).maybe(reload).child(field).child(actions(Some(back), [draft, save]))
    };
    panel(&editor.label, WIDTH, instructions_close)
        .child(text(editor.path.as_str()).prop("mono", true).prop("size", "small").prop("tone", "muted").prop("truncate", true).prop("title", editor.path.as_str()))
        .child(body)
}

/// An icon button that opens the file at `path` in your editor, for a row with little room.
fn open_icon(path: &str) -> Node {
    let owned = path.to_owned();
    icon_button("Open", &icons::EXTERNAL_LINK, move || open(&owned)).tooltip(&format!("Opens {path} in your editor"))
}

/// The button that opens the file at `path` in your editor.
fn open_button(path: &str) -> Node {
    let owned = path.to_owned();
    button("Open", "outline", false, move || open(&owned)).prop("size", "sm").prop("title", format!("Opens {path} in your editor"))
}

fn permissions_dialog(setup: &Setup) -> Node {
    // The mode a new session starts in, and the settings that set it.
    let mode = setup.mode.as_ref().map(|mode| {
        let name = mode_name(mode.mode.as_deref().unwrap_or("default"));
        let from = match (&mode.mode, &mode.from) {
            (None, _) => Some("Claude Code's default".to_owned()),
            (Some(_), from) => from.as_ref().map(|from| format!("set in {from}")),
        };
        row().prop("gap", "s").prop("align", "baseline").child(muted("Default mode")).child(text(name).prop("weight", "strong")).maybe(from.map(small))
    });
    panel("Permissions", WIDTH, close)
        .maybe(mode)
        .children(notices(&setup.outcome))
        .child(filled(&setup.rules, |rules| {
            let count = |behavior: &str| rules.rules.iter().filter(|rule| rule.behavior == behavior).count();
            let labels = [("allow", format!("Allow ({})", count("allow"))), ("ask", format!("Ask ({})", count("ask"))), ("deny", format!("Deny ({})", count("deny")))];
            let options: Vec<(&str, &str)> = labels.iter().map(|(value, label)| (*value, label.as_str())).collect();
            let add = setup.form.is_none().then(|| button("Add rule", "default", false, new_rule).prop("title", "Writes a rule to a settings file, once you confirm"));
            let bar = row()
                .prop("gap", "s")
                .prop("align", "center")
                .prop("wrap", true)
                .child(chips("Rules", &options, &setup.behavior, set_behavior))
                .child(stack().prop("grow", true).child(search_field("Search rules", &setup.query, set_query)))
                .maybe(add);
            let form = setup.form.as_ref().map(|form| rule_form(setup, form));
            stack().prop("gap", "l").children(notices(&rules.notices)).child(bar).maybe(form).child(rule_list(setup, &rules.rules))
        }))
        .child(small("Remove changes the settings file a rule is in. Rules your organization, the command line or this session set stay as they are."))
}

/// The form for a new rule: the rule as you type it, whether it allows, asks or denies, and the settings file it goes in.
/// Review asks before anything is written, in its place.
fn rule_form(setup: &Setup, form: &RuleForm) -> Node {
    if let Some(edit) = setup.pending.as_ref().filter(|edit| matches!(edit, Edit::AddRule { .. })) {
        return asking(setup, edit);
    }
    let files: Vec<(String, String)> = FILES.iter().map(|file| (file.to_string(), place(file, setup.user_dir.as_deref()))).collect();
    let field = text_input("Rule", &form.rule, set_rule).prop("placeholder", "Bash(npm run test:*)").prop("autoFocus", true);
    let choices = row()
        .prop("gap", "s")
        .prop("align", "center")
        .prop("wrap", true)
        .child(chips("Behavior", &[("allow", "Allow"), ("ask", "Ask"), ("deny", "Deny")], &form.behavior, set_rule_behavior))
        .child(select("Save in", &files, &form.file, set_rule_file));
    let buttons = actions(Some(button("Cancel", "ghost", false, close_form)), [button("Review", "default", false, review).prop("disabled", form.rule.trim().is_empty())]);
    stack()
        .prop("gap", "l")
        .child(heading(3, "New rule"))
        .child(field)
        .child(small("A tool, or a tool and what it may do in parentheses, like Bash(npm run test:*) or WebFetch(domain:example.com)."))
        .child(choices)
        .child(buttons)
}

fn rule_list(setup: &Setup, rules: &[Rule]) -> Node {
    let wanted = setup.query.trim().to_lowercase();
    let mut budget = Budget::default();
    let rows: Vec<Node> = rules
        .iter()
        .enumerate()
        .filter(|(_, rule)| rule.behavior == setup.behavior && (rule.rule.to_lowercase().contains(&wanted) || source_label(&rule.source).to_lowercase().contains(&wanted)))
        .filter_map(|(at, rule)| budget.take(rule_row(setup, at, rule)))
        .collect();
    if rows.is_empty() {
        return small(if wanted.is_empty() { format!("No {} rules.", setup.behavior) } else { format!("Nothing matches “{}”.", setup.query.trim()) });
    }
    let more = (budget.left > 0).then(|| small(format!("{} more. Search to find them.", budget.left)));
    stack().prop("gap", "l").children(rows).maybe(more)
}

/// A rule: as it is written, Claude Code's reading of it, where it is set, and Remove when it is in one of your settings
/// files.
fn rule_row(setup: &Setup, at: usize, rule: &Rule) -> Node {
    let remove = Edit::remove_rule(rule);
    if let Some(edit) = remove.as_ref().filter(|edit| setup.pending.as_ref() == Some(*edit)) {
        return asking(setup, edit).key(format!("rule-{at}"));
    }
    let written = text(rule.rule.as_str()).prop("mono", true).prop("size", "small").prop("truncate", true).prop("title", rule.rule.as_str());
    let reading = rule.reading.as_ref().map(|(before, part, after)| {
        Node::new("Text").prop("size", "small").prop("tone", "muted").child(text(before.as_str())).child(text(part.as_str()).prop("weight", "medium")).child(text(after.as_str()))
    });
    let ignored = rule.ignored.then(|| badge("Not in effect", Some("warn")).prop("title", "Your organization's settings allow only their own rules"));
    let mut from = small(source_label(&rule.source)).prop("truncate", true);
    if let Some(file) = source_path(&rule.source, setup.user_dir.as_deref()) {
        from = from.prop("title", file);
    }
    row()
        .prop("gap", "s")
        // The source and Remove sit in the middle of the rule, whether it takes one line or two.
        .prop("align", "center")
        .key(format!("rule-{at}"))
        .child(stack().prop("grow", true).prop("gap", "xs").child(written).maybe(reading))
        .maybe(ignored)
        // One width for every row, so the sources form a column.
        .child(stack().prop("width", SOURCE_WIDTH).child(from))
        // Reserved for a rule that has no Remove, so its source is in the column too.
        .child(column(REMOVE_WIDTH, remove.map(|edit| remove_button(edit, source_label(&rule.source)))))
}

fn close() {
    chat::with(|c| (c.session.setup.open, c.session.setup.editor) = (None, None));
}

fn open_editor(path: &str, label: &str) {
    let (cwd, path) = (chat::with(|c| c.cwd.clone()), path.to_owned());
    chat::with(|c| c.session.setup.editor = Some(Editor::new(&path, label)));
    task::spawn(async move {
        let found = read_file(&cwd, &path).await;
        chat::with(|c| {
            let Some(editor) = c.session.setup.editor.as_mut().filter(|editor| editor.path == path) else { return };
            editor.reading = false;
            match found {
                Ok(text) => {
                    editor.exists = text.is_some();
                    editor.original = text.unwrap_or_default();
                    editor.text = editor.original.clone();
                    (editor.changed, editor.notice) = (false, None);
                }
                // A file that can't be shown goes back to the list, with why.
                Err(why) => (c.session.setup.editor, c.session.setup.outcome) = (None, vec![("danger", why)]),
            }
        });
    });
}

async fn read_file(cwd: &str, path: &str) -> Result<Option<String>, String> {
    instructions::read_outcome(host::exec_in(cwd, "cat", &[path]).await)
}

/// Reads the file again and replaces what is typed with it, after a change on disk.
fn instructions_reload() {
    if let Some((path, label)) = chat::with(|c| c.session.setup.editor.as_ref().map(|editor| (editor.path.clone(), editor.label.clone()))) {
        open_editor(&path, &label);
    }
}

fn instructions_typed(text: String) {
    chat::with(|c| {
        if let Some(editor) = c.session.setup.editor.as_mut() {
            editor.text = text;
            editor.notice = None;
        }
    });
}

/// Back to the lists, dropping what was typed.
fn instructions_close() {
    chat::with(|c| c.session.setup.editor = None);
}

/// Saves the text, from the click on Save: reads the file once more and refuses when it is not what was opened, then
/// writes it. The write follows the click, which is the only time Wings lets a page write a file.
fn instructions_save() {
    let started = chat::with(|c| {
        let editor = c.session.setup.editor.as_mut().filter(|editor| editor.dirty() && !editor.saving)?;
        editor.saving = true;
        editor.notice = None;
        Some((c.cwd.clone(), editor.path.clone(), editor.text.clone(), editor.original.clone(), editor.exists))
    });
    let Some((cwd, path, text, original, existed)) = started else { return };
    task::spawn(async move {
        let outcome = match read_file(&cwd, &path).await {
            Ok(on_disk) if on_disk.as_deref().unwrap_or_default() != original || on_disk.is_some() != existed => Err(None),
            Ok(_) => host::write_text_file(&path, &text).await.map(drop).map_err(Some),
            Err(why) => Err(Some(why)),
        };
        let saved = outcome.is_ok();
        chat::with(|c| {
            let Some(editor) = c.session.setup.editor.as_mut().filter(|editor| editor.path == path) else { return };
            editor.saving = false;
            match outcome {
                Ok(()) => {
                    (editor.original, editor.exists) = (text, true);
                    editor.notice = Some(("success", "Saved.".into()));
                }
                Err(None) => {
                    editor.changed = true;
                    editor.notice = Some(("warn", "This file changed on disk since you opened it, so nothing was saved. Reload shows the new text and drops your changes.".into()));
                }
                Err(Some(why)) => editor.notice = Some(("danger", why)),
            }
        });
        if saved {
            // The list shows the room the file takes, which the change moved.
            chat::write(|_, _| Some(setup::reread_memory()));
        }
    });
}

/// Asks Claude to write or improve the file, from the click on Draft for me, and goes back to the chat to watch it.
fn instructions_draft() {
    let prompt = chat::with(|c| c.session.setup.editor.as_ref().filter(|editor| !editor.reading && !editor.dirty()).map(Editor::draft_prompt));
    if let Some(prompt) = prompt {
        chat::with(|c| (c.session.setup.open, c.session.setup.editor) = (None, None));
        chat::send_text(&prompt);
    }
}

fn set_behavior(behavior: &str) {
    chat::with(|c| c.session.setup.behavior = behavior.to_owned());
}

fn set_query(query: &str) {
    chat::with(|c| c.session.setup.query = query.to_owned());
}

/// Opens `path` in your editor, from your click on its button; a refusal shows in the dialog.
fn open(path: &str) {
    let opening = host::open_file(path, None);
    task::spawn(async move {
        if let Err(why) = opening.await {
            chat::with(|c| c.session.setup.outcome = vec![("danger", why)]);
        }
    });
}

/// Puts `path` on the clipboard, from your click on its button, and marks that row Copied.
fn copy(path: &str) {
    chat::with(|c| c.session.setup.copied = Some(path.to_owned()));
    drop(host::copy_text(&path));
}

/// Shows `edit` with what it changes, to confirm. Nothing is written yet.
fn ask(edit: Edit) {
    chat::with(|c| c.session.setup.ask(edit));
}

fn cancel() {
    chat::with(|c| c.session.setup.cancel());
}

/// Makes the change shown, from your click on its button and nothing else, then reads its list again, which goes to
/// Claude Code with that same click.
fn confirm() {
    let Some((edit, account, cwd)) = chat::with(|c| Some((c.session.setup.confirm()?, chat::account(c, c.session.id.as_deref()), c.cwd.clone()))) else {
        return;
    };
    task::spawn(async move {
        let outcome = setup::run(&account, &cwd, &edit).await;
        let saved = outcome.is_ok();
        chat::with(|c| c.session.setup.saved(&edit, outcome));
        if saved {
            host::sleep(RELIST_MS).await;
            chat::write(|_, _| Some(edit.reread()));
        }
    });
}

fn new_rule() {
    chat::with(|c| c.session.setup.new_rule());
}

fn close_form() {
    chat::with(|c| c.session.setup.form = None);
}

fn review() {
    chat::with(|c| c.session.setup.review_rule());
}

fn with_form(change: impl FnOnce(&mut RuleForm)) {
    chat::with(|c| {
        if let Some(form) = &mut c.session.setup.form {
            change(form);
        }
    });
}

fn set_rule(rule: String) {
    with_form(|form| form.rule = rule);
}

fn set_rule_behavior(behavior: &str) {
    with_form(|form| form.behavior = behavior.to_owned());
}

fn set_rule_file(file: &str) {
    with_form(|form| form.file = file.to_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A long path keeps where it starts and the file's name, and a short one is left whole.
    #[test]
    fn a_long_title_is_cut_in_the_middle() {
        assert_eq!(short_title("docs/style.md"), "docs/style.md");
        assert_eq!(short_title("~/.claude/plugins/data/dev-core-ai-setup/rules/evidence-first.instruction.md"), "~/…/rules/evidence-first.instruction.md");
        assert_eq!(short_title("/Users/me/Desktop/shop/packages/checkout/src/discount/rules.md"), "/…/packages/checkout/src/discount/rules.md");
        assert_eq!(short_title(&"x".repeat(60)).chars().count(), TITLE_CHARS);
    }

    use serde_json::{Value, json};
    use std::{cell::RefCell, rc::Rc};

    const FILE: &str = "/work/shop/CLAUDE.md";

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    /// Wings as the dialog asks it: the file on disk is `disk` (None for one not there), `cat` reads it, every call is kept.
    fn wings(disk: Rc<RefCell<Option<String>>>) -> Calls {
        let calls = Calls::default();
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            match (method, params["program"].as_str()) {
                ("exec", Some("cat")) => Ok(match disk.borrow().as_deref() {
                    Some(text) => json!({ "code": 0, "stdout": text, "stderr": "" }),
                    None => json!({ "code": 1, "stdout": "", "stderr": "cat: /work/shop/CLAUDE.md: No such file or directory" }),
                }),
                _ => Ok(Value::Null),
            }
        });
        // Claude Code runs in the chat, so what it is told can be written.
        chat::with(|c| c.input = Some(crate::link::testing::input()));
        calls
    }

    fn called(calls: &Calls, method: &str) -> Vec<Value> {
        calls.borrow().iter().filter(|(name, _)| name == method).map(|(_, params)| params.clone()).collect()
    }

    fn ready() {
        chat::with(|c| {
            c.cwd = "/work/shop".into();
            c.session.items.clear();
            c.session.setup = Setup::default();
            c.session.setup.open = Some(Which::Memory);
        });
    }

    fn editor() -> Option<Editor> {
        chat::with(|c| c.session.setup.editor.clone())
    }

    fn shown() -> String {
        chat::with(|c| dialog(c)).map(|node| wings_plugin::ui::tree_json(node).to_string()).unwrap_or_default()
    }

    #[test]
    fn only_the_instruction_files_the_manifest_lists_have_an_edit_button() {
        assert!(instructions::editable("/work/shop/CLAUDE.md") && instructions::editable("/Users/me/.claude/CLAUDE.md") && instructions::editable("/work/shop/CLAUDE.local.md"));
        assert!(!instructions::editable("/work/shop/notes.md") && !instructions::editable("CLAUDE.md") && !instructions::editable("/work/shop/CLAUDE.md.bak"));
        let row = |path: &str, exists: bool| wings_plugin::ui::tree_json(file_row(&Setup::default(), &File { label: "Project instructions".into(), description: String::new(), path: path.into(), exists, depth: 0 })).to_string();
        assert!(row(FILE, true).contains("\"Edit\""));
        assert!(row(FILE, false).contains("\"Create\"") && !row(FILE, false).contains("\"Open\""));
        assert!(!row("/work/shop/docs/guide.md", true).contains("\"Edit\""));
    }

    #[test]
    fn edit_reads_the_file_and_shows_it_in_a_text_box() {
        ready();
        let calls = wings(Rc::new(RefCell::new(Some("# Shop\nRun make test\n".into()))));
        open_editor(FILE, "Project instructions");
        assert!(editor().unwrap().reading);
        assert!(shown().contains("Loading"), "{}", shown());
        task::block_on(async {});
        let read = editor().unwrap();
        assert_eq!((read.reading, read.exists, read.original.as_str(), read.text.as_str()), (false, true, "# Shop\nRun make test\n", "# Shop\nRun make test\n"));
        assert!(!read.dirty());
        assert_eq!(called(&calls, "exec")[0]["args"], json!([FILE]));
        let drawn = shown();
        assert!(drawn.contains("\"Textarea\"") && drawn.contains("Run make test") && drawn.contains("Draft for me") && drawn.contains("\"Save\""), "{drawn}");
    }

    #[test]
    fn a_file_not_made_yet_opens_empty_and_a_file_too_big_goes_back_with_why() {
        ready();
        wings(Rc::new(RefCell::new(None)));
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        let made = editor().unwrap();
        assert!(!made.exists && made.text.is_empty() && !made.dirty());
        instructions_typed("# New".into());
        assert!(editor().unwrap().dirty(), "text for a file that isn't there yet is something to save");
        ready();
        wings(Rc::new(RefCell::new(Some("x".repeat(160_000)))));
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        assert!(editor().is_none());
        assert!(chat::with(|c| c.session.setup.outcome[0].1.contains("Open it in your editor")));
    }

    #[test]
    fn save_writes_the_text_through_the_host_once_the_file_is_as_it_was_opened() {
        ready();
        let disk = Rc::new(RefCell::new(Some("old\n".to_owned())));
        let calls = wings(disk);
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        // Nothing typed: Save does nothing.
        instructions_save();
        task::block_on(async {});
        assert!(called(&calls, "writeTextFile").is_empty());
        instructions_typed("new\n".into());
        assert!(shown().contains("Discard changes"));
        instructions_save();
        task::block_on(async {});
        assert_eq!(called(&calls, "writeTextFile"), [json!({ "path": FILE, "text": "new\n" })]);
        let saved = editor().unwrap();
        assert_eq!((saved.original.as_str(), saved.dirty(), saved.saving), ("new\n", false, false));
        assert_eq!(saved.notice, Some(("success", "Saved.".into())));
        // The list's token count is read again.
        assert!(crate::link::testing::writes(&calls.borrow()).iter().any(|text| text.contains("get_context_usage")));
    }

    #[test]
    fn save_refuses_a_file_that_changed_on_disk_meanwhile_and_reload_takes_the_new_text() {
        ready();
        let disk = Rc::new(RefCell::new(Some("old\n".to_owned())));
        let calls = wings(disk.clone());
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        instructions_typed("mine\n".into());
        // Claude edited the file while the dialog was open.
        *disk.borrow_mut() = Some("claudes\n".into());
        instructions_save();
        task::block_on(async {});
        assert!(called(&calls, "writeTextFile").is_empty());
        let held = editor().unwrap();
        assert!(held.changed && held.text == "mine\n" && held.notice.as_ref().is_some_and(|(tone, _)| *tone == "warn"));
        assert!(shown().contains("Reload"));
        instructions_reload();
        task::block_on(async {});
        let fresh = editor().unwrap();
        assert_eq!((fresh.text.as_str(), fresh.changed, fresh.dirty()), ("claudes\n", false, false));
    }

    #[test]
    fn a_refused_write_shows_why_and_keeps_the_text() {
        ready();
        let disk = Rc::new(RefCell::new(Some("old\n".to_owned())));
        host::testing::answer(move |method, params| match (method, params["program"].as_str()) {
            ("exec", Some("cat")) => Ok(json!({ "code": 0, "stdout": disk.borrow().clone().unwrap(), "stderr": "" })),
            ("writeTextFile", _) => Err("A page can save a file only right after you click or type in it".into()),
            _ => Ok(Value::Null),
        });
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        instructions_typed("new\n".into());
        instructions_save();
        task::block_on(async {});
        let held = editor().unwrap();
        assert_eq!((held.text.as_str(), held.original.as_str(), held.dirty()), ("new\n", "old\n", true));
        assert_eq!(held.notice, Some(("danger", "A page can save a file only right after you click or type in it".into())));
    }

    #[test]
    fn draft_for_me_asks_claude_in_the_chat_to_write_or_improve_the_file_and_waits_for_a_save() {
        ready();
        wings(Rc::new(RefCell::new(Some("# Shop\n".to_owned()))));
        open_editor(FILE, "Project instructions");
        task::block_on(async {});
        instructions_typed("# Shop\nedited\n".into());
        instructions_draft();
        assert!(editor().is_some(), "unsaved text isn't what Claude would work on");
        instructions_typed("# Shop\n".into());
        instructions_draft();
        // The dialog closes and the message is yours in the chat.
        assert!(editor().is_none() && chat::with(|c| c.session.setup.open.is_none()));
        let said = chat::with(|c| c.session.items.iter().filter_map(|item| if let crate::session::Item::User(said) = item { Some(said.clone()) } else { None }).collect::<Vec<_>>());
        assert_eq!(said.len(), 1);
        assert!(said[0].contains("Improve the instructions file `/work/shop/CLAUDE.md`") && said[0].contains("Edit the file in place"), "{said:?}");
        // A file with nothing in it is written new.
        let empty = Editor { reading: false, exists: false, ..Editor::new(FILE, "Project instructions") };
        // Without Claude Code running there is no one to ask.
        let idle = wings_plugin::ui::tree_json(editor_dialog(&Editor { reading: false, exists: true, ..Editor::new(FILE, "Project instructions") }, false)).to_string();
        assert!(idle.contains("Draft for me") && idle.contains("\"disabled\":true"), "{idle}");
        assert!(empty.draft_prompt().starts_with("Draft the instructions file `/work/shop/CLAUDE.md`"));
    }
}

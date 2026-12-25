//! The Context pane of a project's coordinator (`pane.rs`): what every thread and this chat start from. The home's `CLAUDE.md`
//! as instructions to edit and save, the repos it works in (changed in Wings' Edit project dialog), `MEMORY.md` as it is, and the
//! files in `context/`. It is read when the pane opens and after a save, never on a timer. Its Models section picks the model the
//! project chats start on and the model and effort for threads (`threads::models_key`).

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    format::plural,
    host, task,
    ui::{Node, button, card, muted, row, rows_card, select, stack, text, textarea},
};

use crate::{
    chat::{self, Chat},
    instructions,
    threads::{self, kv},
    threads_pane,
    view::{effort_name, message_text},
};

/// Where the memory's text keys start, past the conversation's rows and the thread report's.
const MEMORY_AT: usize = 6_000_000;

/// One repo of the home: its name, its folder, and whether Wings no longer lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Repo {
    pub name: String,
    pub path: String,
    pub missing: bool,
}

#[derive(Default)]
struct Ctx {
    /// `CLAUDE.md` as read: None while it is being read, "" for one that isn't there.
    original: Option<String>,
    text: String,
    saving: bool,
    notice: Option<(&'static str, String)>,
    memory: Option<String>,
    files: Vec<String>,
    repos: Vec<Repo>,
}

thread_local! {
    static CTX: RefCell<Ctx> = RefCell::new(Ctx::default());
}

fn claude_md(home: &str) -> String {
    wings_plugin::paths::join(home, "CLAUDE.md")
}

/// The repos of the home `home` among `projects`: those Wings lists by name, and the ones it doesn't any more as missing.
fn repos_of(projects: &[Value], home: &str) -> Vec<Repo> {
    crate::coordinator::repos(projects, home)
        .unwrap_or_default()
        .into_iter()
        .map(|path| match projects.iter().find(|project| project["id"] == path.as_str()) {
            Some(project) => Repo { name: project["name"].as_str().unwrap_or_else(|| wings_plugin::format::basename(&path)).to_owned(), path, missing: false },
            None => Repo { name: wings_plugin::format::basename(&path).to_owned(), path, missing: true },
        })
        .collect()
}

/// The projects Wings lists changed: the repos shown follow.
pub fn heard(projects: &[Value], home: &str) {
    let repos = repos_of(projects, home);
    CTX.with(|ctx| ctx.borrow_mut().repos = repos);
}

/// Reads the home's `CLAUDE.md`, its `MEMORY.md` and its `context/` folder, as the pane opens. What is typed and unsaved stays.
pub fn load() {
    let Some(home) = chat::with(|c| c.home.clone()) else { return };
    task::spawn(async move {
        let read = |name: &str| host::exec_in(&home, "cat", &[&wings_plugin::paths::join(&home, name)]);
        let instructions_text = instructions::read_outcome(read("CLAUDE.md").await);
        let memory = instructions::read_outcome(read("MEMORY.md").await);
        let listed = host::exec_in(&home, "ls", &["-1", "-p", &wings_plugin::paths::join(&home, "context")]).await;
        let files: Vec<String> = match listed {
            Ok(out) if out["code"].as_i64() == Some(0) => out["stdout"].as_str().unwrap_or_default().lines().map(str::trim).filter(|line| !line.is_empty()).map(str::to_owned).collect(),
            _ => Vec::new(),
        };
        let projects = host::projects().await.unwrap_or_default();
        CTX.with(|ctx| {
            let mut ctx = ctx.borrow_mut();
            let dirty = ctx.original.as_ref().is_some_and(|original| *original != ctx.text);
            match instructions_text {
                Ok(read) if !dirty => {
                    let read = read.unwrap_or_default();
                    ctx.text = read.clone();
                    ctx.original = Some(read);
                }
                Ok(_) => {}
                Err(why) => ctx.notice = Some(("danger", why)),
            }
            ctx.memory = memory.ok().flatten().filter(|text| !text.trim().is_empty());
            ctx.files = files;
            ctx.repos = repos_of(projects.as_array().map_or(&[][..], Vec::as_slice), &home);
        });
        chat::with(|_| ());
    });
}

fn typed(text: String) {
    CTX.with(|ctx| {
        let mut ctx = ctx.borrow_mut();
        ctx.text = text;
        ctx.notice = None;
    });
}

fn dirty() -> bool {
    CTX.with(|ctx| ctx.borrow().original.as_ref().is_some_and(|original| *original != ctx.borrow().text))
}

/// A click on Save: reads the file once more and refuses when it isn't what was opened (Claude or an editor changed it), then
/// writes it. The write follows the click, the only time Wings lets a page write a file.
fn save() {
    let started = CTX.with(|ctx| {
        let mut ctx = ctx.borrow_mut();
        let original = ctx.original.clone().filter(|original| *original != ctx.text && !ctx.saving)?;
        ctx.saving = true;
        ctx.notice = None;
        Some((original, ctx.text.clone()))
    });
    let Some(((original, text), home)) = started.zip(chat::with(|c| c.home.clone())) else { return };
    task::spawn(async move {
        let path = claude_md(&home);
        let outcome = match instructions::read_outcome(host::exec_in(&home, "cat", &[&path]).await) {
            Ok(on_disk) if on_disk.as_deref().unwrap_or_default() != original => Err("CLAUDE.md changed on disk since it was opened, so nothing was saved. Close the pane and open it again to see the new text.".to_owned()),
            Ok(_) => host::write_text_file(&path, &text).await.map(drop),
            Err(why) => Err(why),
        };
        CTX.with(|ctx| {
            let mut ctx = ctx.borrow_mut();
            ctx.saving = false;
            ctx.notice = Some(match outcome {
                Ok(()) => {
                    ctx.original = Some(text);
                    ("success", "Saved.".to_owned())
                }
                Err(why) => ("danger", why),
            });
        });
        chat::with(|_| ());
    });
}

fn edit_repos() {
    if let Some(home) = chat::with(|c| c.home.clone()) {
        drop(host::edit_project(&home));
    }
}

fn reveal(path: String) {
    drop(host::reveal_file(&path));
}

fn heading(label: &str) -> Node {
    muted(label).prop("size", "small").prop("weight", "medium")
}

fn instructions_card() -> Node {
    let (value, saving, notice, reading) = CTX.with(|ctx| {
        let ctx = ctx.borrow();
        (ctx.text.clone(), ctx.saving, ctx.notice.clone(), ctx.original.is_none())
    });
    let field = textarea("Instructions", &value, 6, typed).prop("variant", "bare").prop("maxRows", 16).prop("placeholder", "Add instructions every thread and this chat follow").prop("disabled", reading);
    let save = button(if saving { "Saving…" } else { "Save" }, "default", saving, save).prop("size", "sm").prop("disabled", !dirty() || saving).key("context-save");
    let note = notice.map(|(tone, said)| text(said).prop("size", "small").prop("tone", tone));
    card().prop("variant", "well").key("context-instructions").child(stack().prop("gap", "s").child(field).child(row().prop("gap", "s").prop("align", "center").child(stack().prop("grow", true).maybe(note)).child(save)))
}

fn repos_section() -> Node {
    let repos = CTX.with(|ctx| ctx.borrow().repos.clone());
    let threads = threads_pane::the_threads_by_repo();
    let lines = repos.iter().map(|repo| {
        let said = if repo.missing {
            "missing".to_owned()
        } else {
            match threads.iter().find(|(name, _)| name == wings_plugin::format::basename(&repo.path)) {
                Some((_, count)) => plural(*count, "thread"),
                None => String::new(),
            }
        };
        let tone = if repo.missing { "warn" } else { "muted" };
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .key(format!("context-repo-{}", repo.path))
            .child(text(repo.name.as_str()).prop("truncate", true).prop("grow", true).prop("title", repo.path.as_str()))
            .child(text(said).prop("size", "small").prop("tone", tone))
    });
    let list = if repos.is_empty() { muted("No repos in this project.").prop("size", "small") } else { rows_card(lines) };
    stack().prop("gap", "s").key("context-repos").child(list).child(row().child(button("Edit repos…", "outline", false, edit_repos).prop("size", "sm").key("context-edit-repos")))
}

fn memory_section(c: &Chat) -> Node {
    match CTX.with(|ctx| ctx.borrow().memory.clone()) {
        Some(memory) => card().prop("variant", "plain").key("context-memory").child(message_text(MEMORY_AT, &memory, c)),
        None => muted("No memory yet").prop("size", "small").key("context-memory"),
    }
}

fn files_section(c: &Chat) -> Node {
    let (files, home) = (CTX.with(|ctx| ctx.borrow().files.clone()), c.home.clone().unwrap_or_default());
    if files.is_empty() {
        return muted("No files yet. What every thread should read goes in the project's context folder.").prop("size", "small").key("context-files");
    }
    let lines = files.iter().map(|name| {
        // A folder has no file to show in the file manager.
        let shown = name.trim_end_matches('/').to_owned();
        let path = wings_plugin::paths::join(&home, &format!("context/{shown}"));
        let line = row().prop("gap", "s").prop("align", "center").key(format!("context-file-{name}")).child(text(shown.as_str()).prop("truncate", true).prop("grow", true).prop("title", shown.as_str()));
        if name.ends_with('/') { line } else { line.child(button(format!("Show in {}", wings_plugin::paths::file_manager(&home)), "ghost", false, move || reveal(path.clone())).prop("size", "sm")) }
    });
    rows_card(lines).key("context-files")
}

/// A pick in the Models section, kept for the home: `chat` for its project chats, which also switches this one's session now, as
/// its own model menu does, `threads` and `effort` for the threads it starts next. An empty `value` is Claude Code's default.
fn pick(key: &'static str, value: &str) {
    let Some(home) = chat::with(|c| c.home.clone()) else { return };
    let mut models = kv::get(&threads::models_key(&home));
    if !models.is_object() {
        models = json!({});
    }
    match value {
        "" => drop(models.as_object_mut().and_then(|models| models.remove(key))),
        value => models[key] = json!(value),
    }
    // A threads model that takes another set of levels drops the effort picked for the one before.
    if key == "threads" && models["effort"].as_str().is_some_and(|effort| !chat::with(|c| efforts(c, value).iter().any(|level| level == effort))) {
        models.as_object_mut().map(|models| models.remove("effort"));
    }
    kv::set(&threads::models_key(&home), &models);
    if key == "chat" {
        chat::switch_model(if value.is_empty() { "default" } else { value });
    }
    chat::with(|_| ());
}

/// The effort levels `model` takes, as this chat's Claude Code lists them: Claude Code's default model's for "".
fn efforts(c: &Chat, model: &str) -> Vec<String> {
    let model = if model.is_empty() { "default" } else { model };
    c.session.models.iter().find(|listed| listed.value == model).map(|listed| listed.efforts.clone()).unwrap_or_default()
}

fn models_section(c: &Chat) -> Node {
    let models = c.home.as_deref().map(|home| kv::get(&threads::models_key(home))).unwrap_or_default();
    let set = |key: &str| models[key].as_str().unwrap_or_default().to_owned();
    let (chat_model, thread_model, effort) = (set("chat"), set("threads"), set("effort"));
    // Claude Code's default, then the models its menu lists, and one kept that it doesn't list any more by its value.
    let listed = |value: &str| {
        let mut options = vec![(String::new(), "Claude Code's default".to_owned())];
        options.extend(c.session.models.iter().filter(|model| model.value != "default").map(|model| (model.value.clone(), model.name.clone())));
        if !options.iter().any(|(known, _)| known == value) {
            options.push((value.to_owned(), value.to_owned()));
        }
        options
    };
    let line = |label: &str, control: Node| row().prop("gap", "s").prop("align", "center").child(text(label).prop("grow", true).prop("truncate", true)).child(control);
    let mut lines = vec![
        line("Project chat", select("Project chat model", &listed(&chat_model), &chat_model, |picked| pick("chat", picked)).prop("variant", "ghost")).key("context-model-chat"),
        line("Threads", select("Threads model", &listed(&thread_model), &thread_model, |picked| pick("threads", picked)).prop("variant", "ghost")).key("context-model-threads"),
    ];
    let levels = efforts(c, &thread_model);
    if !levels.is_empty() || !effort.is_empty() {
        let mut options = vec![(String::new(), "The model's default".to_owned())];
        options.extend(levels.iter().map(|level| (level.clone(), effort_name(level))));
        lines.push(line("Thread effort", select("Thread effort", &options, &effort, |picked| pick("effort", picked)).prop("variant", "ghost")).key("context-model-effort"));
    }
    rows_card(lines).key("context-models")
}

/// The pane's body, which `load` filled.
pub fn body(c: &Chat) -> Vec<Node> {
    vec![
        stack()
            .prop("gap", "m")
            .key("context")
            .child(stack().prop("gap", "xs").child(heading("Instructions")).child(instructions_card()))
            .child(stack().prop("gap", "xs").child(heading("Models")).child(models_section(c)))
            .child(stack().prop("gap", "xs").child(heading("Repos")).child(repos_section()))
            .child(stack().prop("gap", "xs").child(heading("Memory")).child(memory_section(c)))
            .child(stack().prop("gap", "xs").child(heading("Files")).child(files_section(c))),
    ]
}

#[cfg(test)]
pub fn reset() {
    CTX.with(|ctx| *ctx.borrow_mut() = Ctx::default());
}

#[cfg(test)]
pub fn the_repos() -> Vec<Repo> {
    CTX.with(|ctx| ctx.borrow().repos.clone())
}

#[cfg(test)]
pub fn type_instructions(text: &str) {
    typed(text.to_owned());
}

#[cfg(test)]
pub fn save_instructions() {
    save();
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::json;
    use wings_plugin::{task::block_on, ui::tree_json};

    use super::*;
    use crate::session::Session;

    const HOME: &str = "/home/u/Wings Projects/Shop";

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    /// A coordinator whose home has `claude_md` and a `context/` folder, and a repo Wings no longer lists.
    fn project(claude_md: Option<&'static str>) -> Calls {
        let calls: Calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(match method {
                "exec" if params["args"][0] == format!("{HOME}/CLAUDE.md") => match claude_md {
                    Some(text) => json!({ "code": 0, "stdout": text }),
                    None => json!({ "code": 1, "stderr": "No such file or directory" }),
                },
                "exec" if params["program"] == "ls" => json!({ "code": 0, "stdout": "api-contract.md\nnotes/\n" }),
                "exec" => json!({ "code": 1, "stderr": "No such file or directory" }),
                "projects" => json!([
                    { "id": "/work/shop-web", "name": "shop-web", "path": "/work/shop-web" },
                    { "id": HOME, "name": "Shop", "path": HOME, "home": { "repos": ["/work/shop-web", "/work/shop-api"] } },
                ]),
                _ => Value::Null,
            })
        });
        chat::with(|c| {
            c.home = Some(HOME.into());
            c.session = Session::default();
        });
        reset();
        calls
    }

    fn shown() -> String {
        chat::with(|c| tree_json(stack().children(body(c))).to_string())
    }

    #[test]
    fn the_pane_shows_the_instructions_the_repos_with_a_missing_one_no_memory_and_the_files() {
        project(Some("Branch from main."));
        load();
        block_on(async {});
        let page = shown();
        for words in ["Branch from main.", "shop-web", "shop-api", "missing", "Edit repos…", "No memory yet", "api-contract.md", "notes", "Show in Finder"] {
            assert!(page.contains(words), "{words}: {page}");
        }
        assert_eq!(the_repos().iter().map(|repo| (repo.name.as_str(), repo.missing)).collect::<Vec<_>>(), [("shop-web", false), ("shop-api", true)]);
        // A folder has no file to show: one Show in Finder, for the file.
        assert_eq!(page.matches("Show in Finder").count(), 1, "{page}");
    }

    #[test]
    fn with_no_claude_md_the_field_asks_for_instructions_and_saving_writes_the_homes_file_once_it_is_unchanged() {
        let calls = project(None);
        load();
        block_on(async {});
        assert!(shown().contains("Add instructions every thread and this chat follow"));
        type_instructions("Keep the API backwards compatible.");
        save_instructions();
        block_on(async {});
        let written: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "writeTextFile").map(|(_, params)| params.clone()).collect();
        assert_eq!(written, [json!({ "path": format!("{HOME}/CLAUDE.md"), "text": "Keep the API backwards compatible." })]);
        assert!(shown().contains("Saved."));
        // Nothing typed since: Save does nothing.
        save_instructions();
        block_on(async {});
        assert_eq!(calls.borrow().iter().filter(|(method, _)| method == "writeTextFile").count(), 1);
    }

    #[test]
    fn the_models_picked_are_kept_for_the_home_and_the_project_chats_switches_its_running_session() {
        let calls = project(Some("x"));
        chat::with(|c| {
            let model = |value: &str, name: &str, efforts: &[&str]| crate::session::Model { value: value.into(), name: name.into(), efforts: efforts.iter().map(|effort| (*effort).to_owned()).collect(), resolved: format!("claude-{value}"), fast: false, description: String::new(), overflow: false };
            c.session.models = vec![model("default", "Default (recommended)", &["low", "medium", "high"]), model("opus", "Opus 5.5", &["low", "medium", "high", "xhigh"]), model("haiku", "Haiku 5.5", &[])];
            c.session.model = Some("default".into());
            c.session.id = Some("coord-1".into());
            c.input = Some(crate::link::testing::input());
        });
        let page = shown();
        for words in ["Models", "Project chat", "Threads", "Claude Code's default", "Opus 5.5", "Thread effort", "The model's default"] {
            assert!(page.contains(words), "{words}: {page}");
        }
        pick("chat", "opus");
        pick("threads", "opus");
        pick("effort", "xhigh");
        assert_eq!(kv::get(&threads::models_key(HOME)), json!({ "chat": "opus", "threads": "opus", "effort": "xhigh" }));
        assert!(shown().contains("Extra high"));
        block_on(async {});
        let written = crate::link::testing::writes(&calls.borrow());
        assert!(written.len() == 1 && written[0].contains("set_model") && written[0].contains("opus"), "the project chat switches now: {written:?}");
        // A threads model with no effort levels drops the effort, and Claude Code's default clears the pick.
        pick("threads", "haiku");
        pick("chat", "");
        assert_eq!(kv::get(&threads::models_key(HOME)), json!({ "threads": "haiku" }));
        assert!(!shown().contains("Thread effort"));
    }

    #[test]
    fn edit_repos_asks_wings_for_the_edit_dialog_of_this_home() {
        let calls = project(Some("x"));
        edit_repos();
        block_on(async {});
        let asked: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "editProject").map(|(_, params)| params.clone()).collect();
        assert_eq!(asked, [json!({ "home": HOME })]);
    }
}

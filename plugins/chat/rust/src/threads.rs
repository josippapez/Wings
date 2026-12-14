//! A project's threads: the work a coordinator (`coordinator.rs`) hands to a chat in a repo's own worktree. A home can have
//! several coordinators, its project chats, and each owns the threads it started. The registry is chat plugin storage with
//! one writer per key: `thread/<home>/<id>` is made by `start_thread` and after that kept by the thread's own page
//! (`thread_mail.rs`), `coordinator/<session>` and `project-chat/<home>/<chat>` by the coordinator's page, `mail/...` by the
//! thread and drained by the coordinator, `steer/<thread>/<stamp>` by `message_thread` and drained by the thread's page. The
//! tools are for a coordinator's session only: one that has no `coordinator/<session>` entry is refused.

use serde_json::{Value, json};
use wings_plugin::{host, pages, task, tools};

/// What a thread's page tells main when no coordinator page was there to take its report.
pub const UNHEARD: &str = "thread-report-unheard";
/// What a page tells the main when it changed the registry, so the sidebar's Threads section is made again.
pub const CHANGED: &str = "threads-changed";

const MANIFEST: &str = include_str!("../../wings-plugin.json");

/// How many branch names are tried when the one made from the title is taken: `-2`, `-3` ...
const TRIES: u32 = 5;
/// The words of a title a branch name is made of, and the most characters.
const WORDS: usize = 5;
const SLUG_LEN: usize = 40;

/// What the chat plugin keeps. Outside Wings, in the plugin's own tests, nothing is kept by the host, so these tests keep it in memory.
pub mod kv {
    use serde_json::Value;

    #[cfg(not(test))]
    pub fn get(key: &str) -> Value {
        wings_plugin::host::storage::get(key).unwrap_or_default()
    }

    #[cfg(not(test))]
    pub fn set(key: &str, value: &Value) {
        drop(wings_plugin::host::storage::set(key, value));
    }

    #[cfg(not(test))]
    pub fn delete(key: &str) {
        drop(wings_plugin::host::storage::delete(key));
    }

    /// The `(key, value)` pairs whose key starts with `prefix`.
    #[cfg(not(test))]
    pub fn entries(prefix: &str) -> Vec<(String, Value)> {
        let pairs = wings_plugin::host::storage::entries(prefix).unwrap_or_default();
        pairs.as_array().into_iter().flatten().filter_map(|pair| Some((pair[0].as_str()?.to_owned(), pair[1].clone()))).collect()
    }

    #[cfg(test)]
    thread_local! {
        static MEMORY: std::cell::RefCell<std::collections::BTreeMap<String, Value>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    #[cfg(test)]
    pub fn get(key: &str) -> Value {
        MEMORY.with(|memory| memory.borrow().get(key).cloned().unwrap_or_default())
    }

    #[cfg(test)]
    pub fn set(key: &str, value: &Value) {
        // What the host refuses (`wings-plugin-storage`), so a key it wouldn't take fails here too.
        assert!(key.len() <= 128 && key.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/".contains(&b)), "storage refuses the key {key:?}");
        MEMORY.with(|memory| memory.borrow_mut().insert(key.to_owned(), value.clone()));
    }

    #[cfg(test)]
    pub fn delete(key: &str) {
        MEMORY.with(|memory| memory.borrow_mut().remove(key));
    }

    #[cfg(test)]
    pub fn entries(prefix: &str) -> Vec<(String, Value)> {
        MEMORY.with(|memory| memory.borrow().iter().filter(|(key, _)| key.starts_with(prefix)).map(|(key, value)| (key.clone(), value.clone())).collect())
    }
}

/// The part of a key that names a home. Storage keys are letters, digits and `- _ . : /` up to 128 characters, which a home's folder
/// (spaces, a long path) isn't, so a key holds a hash of it (FNV-1a) and the entry holds the folder.
fn home_part(home: &str) -> String {
    let hash = home.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

pub fn thread_key(home: &str, id: &str) -> String {
    format!("thread/{}/{id}", home_part(home))
}

pub fn coordinator_key(session: &str) -> String {
    format!("coordinator/{session}")
}

/// The project chat Wings opens with the home, whose args name no `chat`. A thread whose entry names no project chat, started
/// before a home had several, is its.
pub const FIRST: &str = "first";

/// The entry of the project chat `chat` of `home`: its title and the session it runs now, which its page keeps.
pub fn chat_key(home: &str, chat: &str) -> String {
    format!("project-chat/{}/{chat}", home_part(home))
}

/// The project chat a thread's entry says started it.
pub fn owner(entry: &Value) -> &str {
    entry["chat"].as_str().filter(|chat| !chat.is_empty()).unwrap_or(FIRST)
}

/// The args a project chat's tab opens with, which a sidebar row opens it by: the app shows the tab open with equal args.
pub fn chat_args(home: &str, chat: &str) -> Value {
    let mut args = json!({ "cwd": home, "home": home, "provider": crate::agent_list::PROVIDER });
    if chat != FIRST {
        args["chat"] = json!(chat);
    }
    args
}

/// A new project chat's id: the time in base 36.
pub fn new_chat_id(now: u64) -> String {
    format!("c{}", base36(now))
}

/// The models the home's chats start on, which the Context pane sets: `chat` for its project chats, `threads` and `effort` for
/// its threads. One left out is Claude Code's default.
pub fn models_key(home: &str) -> String {
    format!("project-models/{}", home_part(home))
}

/// The registry changed: the main makes the sidebar's Threads again.
pub fn changed() {
    wings_plugin::messages::tell(CHANGED, &Value::Null);
}

pub fn mail_prefix(session: &str) -> String {
    format!("mail/{session}/")
}

pub fn steer_prefix(thread: &str) -> String {
    format!("steer/{thread}/")
}

/// The entries under `prefix` whose key ends there in an id, oldest first.
fn listed(prefix: &str) -> Vec<(String, Value)> {
    let mut listed: Vec<(String, Value)> = kv::entries(prefix).into_iter().filter_map(|(key, value)| key.strip_prefix(prefix).filter(|id| !id.contains('/')).map(|id| (id.to_owned(), value))).collect();
    listed.sort_by(|a, b| a.1["created"].as_u64().cmp(&b.1["created"].as_u64()).then_with(|| a.0.cmp(&b.0)));
    listed
}

/// The threads of the home `home`: their ids and registry entries, oldest first.
pub fn threads_of(home: &str) -> Vec<(String, Value)> {
    listed(&thread_key(home, ""))
}

/// The threads of `home` that its project chat `chat` started, oldest first.
pub fn threads_of_chat(home: &str, chat: &str) -> Vec<(String, Value)> {
    threads_of(home).into_iter().filter(|(_, entry)| owner(entry) == chat).collect()
}

/// The project chats of `home` that have run, oldest first.
pub fn chats_of(home: &str) -> Vec<(String, Value)> {
    listed(&chat_key(home, ""))
}

/// A thread's row: a click shows its project chat's tab, which the app reuses for its args, and hands it `select`, which opens
/// the thread in the pane.
fn thread_row(home: &str, id: &str, entry: &Value, parent: Option<String>) -> Value {
    let mut row = json!({ "id": id, "label": entry["title"].as_str().unwrap_or("Thread"), "open": { "view": "chat", "args": chat_args(home, owner(entry)) }, "select": { "thread": id } });
    if let Some(parent) = parent {
        row["parent"] = json!(parent);
    }
    if entry["done"] == true {
        row["icon"] = json!("done");
    } else {
        match entry["state"].as_str() {
            Some("blocked") => row["status"] = json!("waiting"),
            Some("working" | "starting") => row["status"] = json!("working"),
            _ => {}
        }
    }
    row
}

/// What the sidebar's Threads section under the home `home` lists. With one project chat, its threads, newest first. With
/// several, each project chat, newest first, with its threads under it.
pub fn section_rows(home: &str, chats: &[(String, Value)], threads: &[(String, Value)]) -> Value {
    // The project chats that ran, and the owner of a thread none of them is: the first, for threads from before.
    let mut owners: Vec<(String, Value)> = chats.to_vec();
    for (_, entry) in threads {
        if !owners.iter().any(|(chat, _)| chat == owner(entry)) {
            owners.push((owner(entry).to_owned(), Value::Null));
        }
    }
    let rows: Vec<Value> = if owners.len() < 2 {
        threads.iter().rev().map(|(id, entry)| thread_row(home, id, entry, None)).collect()
    } else {
        owners.sort_by(|a, b| b.1["created"].as_u64().cmp(&a.1["created"].as_u64()).then_with(|| b.0.cmp(&a.0)));
        let mut rows = Vec::new();
        for (chat, entry) in &owners {
            let row = format!("chat-{chat}");
            let title = entry["title"].as_str().filter(|title| !title.trim().is_empty()).unwrap_or("Project chat");
            rows.push(json!({ "id": row, "label": title, "mark": "claude", "open": { "view": "chat", "args": chat_args(home, chat) } }));
            rows.extend(threads.iter().rev().filter(|(_, entry)| owner(entry) == chat).map(|(id, entry)| thread_row(home, id, entry, Some(row.clone()))));
        }
        rows
    };
    if rows.is_empty() { Value::Null } else { Value::Array(rows) }
}

/// The past sessions of the threads of `homes`, each under the project chat session that started it and named by the
/// thread's title, which Past sessions lists that way. A thread whose project is gone isn't among them.
pub fn session_parents(homes: &[&str]) -> Value {
    let mut parents = Vec::new();
    for home in homes {
        let chats = chats_of(home);
        for (_, entry) in threads_of(home) {
            let chat = || chats.iter().find(|(chat, _)| chat == owner(&entry)).and_then(|(_, chat)| chat["session"].as_str());
            let parent = entry["coordinator"].as_str().filter(|parent| !parent.is_empty()).or_else(chat);
            if let (Some(session), Some(parent)) = (entry["session"].as_str().filter(|session| !session.is_empty()), parent) {
                parents.push(json!({ "session": session, "parent": parent, "title": entry["title"] }));
            }
        }
    }
    Value::Array(parents)
}

/// Makes the Threads section under every home again, and tells Past sessions which sessions are their threads.
pub async fn publish_now() {
    let Ok(projects) = host::projects().await else { return };
    let homes: Vec<&str> = projects.as_array().into_iter().flatten().filter(|project| project["home"].is_object()).filter_map(|home| home["id"].as_str()).collect();
    for id in &homes {
        drop(host::set_project_section(id, "threads", &section_rows(id, &chats_of(id), &threads_of(id))).await);
    }
    drop(host::set_session_parents(&session_parents(&homes)).await);
}

pub fn publish() {
    task::spawn(publish_now());
}

/// The thread whose worktree is the folder `cwd`: its id, its home and its entry.
pub fn thread_at(cwd: &str) -> Option<(String, String, Value)> {
    let cwd = cwd.trim_end_matches('/');
    kv::entries("thread/").into_iter().find_map(|(key, value)| {
        if value["worktree"].as_str()?.trim_end_matches('/') != cwd {
            return None;
        }
        let id = key.strip_prefix("thread/")?.rsplit_once('/')?.1;
        let home = value["home"].as_str()?.to_owned();
        Some((id.to_owned(), home, value))
    })
}

/// The coordinator session that makes a call, its home and its project chat, or why the call is refused.
fn home_of(context: &Value) -> Result<(String, String, String), String> {
    let session = context["session"]["id"].as_str().filter(|id| !id.is_empty()).ok_or("This tool is for a project's coordinator chat in Wings. The call doesn't come from a Claude Code session.")?;
    let entry = kv::get(&coordinator_key(session));
    let home = entry["home"].as_str().map(str::to_owned).ok_or("This tool is for a project's coordinator chat in Wings, and this session isn't one.")?;
    let chat = entry["chat"].as_str().filter(|chat| !chat.is_empty()).unwrap_or(FIRST).to_owned();
    Ok((session.to_owned(), home, chat))
}

/// The input schema of the tool `name` from the manifest.
fn schema(name: &str) -> Value {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap_or_default();
    manifest["contributes"]["mcpTools"].as_array().and_then(|list| list.iter().find(|tool| tool["name"] == name)).map_or(Value::Null, |tool| tool["inputSchema"].clone())
}

pub fn register() {
    tools::register("start_thread", schema("start_thread"), start_thread);
    tools::register("message_thread", schema("message_thread"), message_thread);
    tools::register("list_threads", schema("list_threads"), list_threads);
    tools::register("stop_thread", schema("stop_thread"), stop_thread);
}

fn text(input: &Value, name: &str) -> Option<String> {
    input[name].as_str().map(str::trim).filter(|text| !text.is_empty()).map(str::to_owned)
}

/// The branch for a thread called `title`: its first words as `claude/fix-the-login-bug`, and from the second `attempt` a number.
fn branch_name(title: &str, attempt: u32) -> String {
    let mut slug = String::new();
    for word in title.split_whitespace().take(WORDS) {
        let word: String = word.chars().map(|ch| if ch.is_ascii_alphanumeric() { ch.to_ascii_lowercase() } else { '-' }).collect();
        for part in word.split('-').filter(|part| !part.is_empty()) {
            if !slug.is_empty() {
                slug.push('-');
            }
            slug.push_str(part);
        }
    }
    slug.truncate(SLUG_LEN);
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "thread" } else { slug };
    if attempt > 1 { format!("claude/{slug}-{attempt}") } else { format!("claude/{slug}") }
}

/// The repo of `home` that `wanted` names by its folder or its name, as the project list calls it.
fn repo_of(projects: &[Value], repos: &[String], wanted: &str) -> Result<String, String> {
    let name_of = |repo: &str| projects.iter().find(|project| project["id"] == repo).and_then(|project| project["name"].as_str()).unwrap_or_else(|| wings_plugin::format::basename(repo)).to_owned();
    let wanted_lower = wanted.to_lowercase();
    let found: Vec<&String> = repos.iter().filter(|repo| repo.as_str() == wanted || name_of(repo).to_lowercase() == wanted_lower).collect();
    match found.as_slice() {
        [one] => Ok((*one).clone()),
        [] => Err(format!("\"{wanted}\" isn't a repo of this project. Its repos are: {}.", repos.iter().map(|repo| name_of(repo)).collect::<Vec<_>>().join(", "))),
        _ => Err(format!("More than one repo is called \"{wanted}\". Pass the folder of one.")),
    }
}

fn base36(now: u64) -> String {
    let mut digits = Vec::new();
    let mut rest = now;
    while rest > 0 {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(rest % 36) as usize]);
        rest /= 36;
    }
    digits.reverse();
    String::from_utf8_lossy(&digits).into_owned()
}

/// A thread's id: the time in base 36, so no two threads of one project share one.
fn new_id(now: u64) -> String {
    format!("t{}", base36(now))
}

async fn start_thread(input: Value, context: Value) -> Result<Value, String> {
    let (session, home, chat) = home_of(&context)?;
    let (Some(repo), Some(title), Some(task)) = (text(&input, "repo"), text(&input, "title"), text(&input, "task")) else {
        return Err("Give repo, title and task.".into());
    };
    let projects = host::projects().await?;
    let projects = projects.as_array().map_or(&[][..], Vec::as_slice);
    let repos = crate::coordinator::repos(projects, &home).ok_or("This project isn't in Wings any more.")?;
    let repo = repo_of(projects, &repos, &repo)?;
    let base = text(&input, "base");
    let mut attempt = 1;
    let made = loop {
        match host::create_worktree(Some(&repo), &branch_name(&title, attempt), base.as_deref()).await {
            // A name that is taken (the branch or its folder): the next one.
            Err(error) if error.contains("already exists") && attempt < TRIES => attempt += 1,
            other => break other.map_err(|why| format!("Wings couldn't make the worktree: {why}"))?,
        }
    };
    let worktree = made["path"].as_str().ok_or("Wings didn't say where it made the worktree.")?.to_owned();
    let branch = branch_name(&title, attempt);
    let now = host::now() as u64;
    let mut id = new_id(now);
    while kv::get(&thread_key(&home, &id)) != Value::Null {
        id.push('x');
    }
    kv::set(
        &thread_key(&home, &id),
        &json!({ "id": id, "home": home, "title": title, "repo": repo, "worktree": worktree, "branch": branch, "session": null, "coordinator": session, "chat": chat, "created": now, "state": "starting", "pr": null, "done": false }),
    );
    publish_now().await;
    let mut args = json!({ "thread": id, "home": home, "cwd": worktree, "provider": crate::agent_list::PROVIDER, "prompt": task, "relayed": true, "openedBy": session });
    // The thread starts on the project's model and effort for threads.
    let models = kv::get(&models_key(&home));
    for (set, arg) in [("threads", "model"), ("effort", "effort")] {
        if let Some(value) = models[set].as_str().filter(|value| !value.is_empty()) {
            args[arg] = json!(value);
        }
    }
    if let Err(why) = host::open_plugin_tab_in("chat", "chat", &repo, &args).await {
        kv::delete(&thread_key(&home, &id));
        publish_now().await;
        return Err(format!("Wings couldn't open the thread's chat: {why}"));
    }
    Ok(json!({ "thread": id, "branch": branch, "worktree": worktree }))
}

/// The line a message to a thread starts with, which the thread's Claude is told isn't something the person typed.
pub fn steer_text(message: &str) -> String {
    format!("(Message from the project's coordinator in Wings, sent through Wings.)\n{message}")
}

/// The same for what the person typed in the Threads pane: it is theirs, not the coordinator's.
pub fn person_text(message: &str) -> String {
    format!("(Message from the person, typed in the project's Threads pane in Wings.)\n{message}")
}

/// Tells the thread `thread` of `home` `message`: its page hears it when it runs, else it waits in storage until the page starts.
/// `person` marks what the person typed in the pane (`Ok(true)` when the page took it, `Ok(false)` when it was queued).
pub async fn steer_thread(home: &str, thread: &str, message: &str, person: bool) -> Result<bool, String> {
    let entry = kv::get(&thread_key(home, thread));
    if entry.is_null() {
        return Err(format!("No thread \"{thread}\" in this project. list_threads names them."));
    }
    let mut told = json!({ "kind": "steer", "text": message });
    if person {
        told["from"] = json!("person");
    }
    if let Some(session) = entry["session"].as_str().filter(|session| !session.is_empty())
        && pages::tell(&crate::subagents::chat_page(session), &told, false).await.is_ok()
    {
        return Ok(true);
    }
    // Its page isn't running: the message waits, and the page takes it when it starts.
    let mut queued = json!({ "text": message });
    if person {
        queued["from"] = json!("person");
    }
    kv::set(&format!("{}{}", steer_prefix(thread), host::now() as u64), &queued);
    Ok(false)
}

async fn message_thread(input: Value, context: Value) -> Result<Value, String> {
    let (_, home, chat) = home_of(&context)?;
    let (Some(thread), Some(message)) = (text(&input, "thread"), text(&input, "message")) else {
        return Err("Give thread and message.".into());
    };
    // Another project chat's thread is its own to steer.
    let entry = kv::get(&thread_key(&home, &thread));
    if !entry.is_null() && owner(&entry) != chat {
        return Err(format!("No thread \"{thread}\" in this project chat. list_threads names them."));
    }
    Ok(match steer_thread(&home, &thread, &message, false).await? {
        true => json!({ "delivered": true }),
        false => json!({ "delivered": false, "queued": true }),
    })
}

async fn list_threads(_: Value, context: Value) -> Result<Value, String> {
    let (_, home, chat) = home_of(&context)?;
    let list: Vec<Value> = threads_of_chat(&home, &chat)
        .into_iter()
        .map(|(id, entry)| json!({ "thread": id, "title": entry["title"], "repo": entry["repo"], "branch": entry["branch"], "worktree": entry["worktree"], "state": entry["state"], "pr": entry["pr"], "done": entry["done"], "model": entry["model"], "effort": entry["effort"], "report": entry["report"]["text"] }))
        .collect();
    Ok(json!({ "threads": list }))
}

/// Ends a thread's turn and its Claude Code, which frees one of the programs Wings runs at once. Its page does it and marks its
/// entry, and a message starts it again on its session (`thread_mail::stop`). With no page running, as after Wings restarted
/// until its tab is shown, the Claude Code plugin still runs it, and it is stopped by the key its page kept.
async fn stop_thread(input: Value, context: Value) -> Result<Value, String> {
    let (_, home, chat) = home_of(&context)?;
    let Some(thread) = text(&input, "thread") else {
        return Err("Give thread.".into());
    };
    let key = thread_key(&home, &thread);
    let mut entry = kv::get(&key);
    if entry.is_null() || owner(&entry) != chat {
        return Err(format!("No thread \"{thread}\" in this project chat. list_threads names them."));
    }
    if let Some(session) = entry["session"].as_str().filter(|session| !session.is_empty())
        && pages::tell(&crate::subagents::chat_page(session), &json!({ "kind": "stop" }), false).await.is_ok()
    {
        return Ok(json!({ "stopped": true }));
    }
    let Some(run) = entry["run"].as_str().filter(|run| !run.is_empty()) else {
        return Err(format!("The thread \"{thread}\" has no running chat Wings can reach. If its tab is open, the person can stop it there."));
    };
    // One that already ended has no run to stop: it is stopped all the same.
    drop(host::call_provider(crate::agent_list::PROVIDER, "ext", &json!({ "session": run, "name": "stop" })).await);
    entry["state"] = json!("stopped");
    entry["run"] = Value::Null;
    kv::set(&key, &entry);
    publish_now().await;
    Ok(json!({ "stopped": true }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use wings_plugin::task::block_on;

    const SESSION: &str = "3c21b0c5-8113-4f55-9493-fa156c3fa369";
    const HOME: &str = "/home/u/Wings Projects/Shop";

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    fn wings() -> Calls {
        let calls: Calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            match method {
                "projects" => Ok(json!([
                    { "id": "/work/shop-web", "name": "shop-web", "path": "/work/shop-web" },
                    { "id": "/work/shop-api", "name": "shop-api", "path": "/work/shop-api" },
                    { "id": HOME, "name": "Shop", "path": HOME, "home": { "repos": ["/work/shop-web", "/work/shop-api"] } },
                ])),
                "createWorktree" => Ok(json!({ "projectId": "/work/shop-web/wt", "path": "/work/shop-web.wt/claude-add-a-cart-badge" })),
                "tellPage" if params["name"] == "chat:s-web" => Ok(Value::Null),
                "tellPage" => Err("no page".into()),
                _ => Ok(Value::Null),
            }
        });
        calls
    }

    fn called(calls: &Calls, method: &str) -> Vec<Value> {
        calls.borrow().iter().filter(|(name, _)| name == method).map(|(_, params)| params.clone()).collect()
    }

    fn coordinator() -> Value {
        kv::set(&coordinator_key(SESSION), &json!({ "home": HOME }));
        json!({ "session": { "id": SESSION } })
    }

    fn start(input: Value, context: Value) -> Result<Value, String> {
        block_on(start_thread(input, context))
    }

    #[test]
    fn only_a_coordinators_session_may_start_a_thread() {
        let calls = wings();
        let input = json!({ "repo": "shop-web", "title": "Add a cart badge", "task": "Show the count." });
        let why = start(input.clone(), json!({ "session": { "id": "someone-else" } })).unwrap_err();
        assert!(why.contains("isn't one"), "{why}");
        assert!(start(input.clone(), json!({})).unwrap_err().contains("doesn't come from a Claude Code session"));
        assert!(called(&calls, "createWorktree").is_empty() && called(&calls, "openView").is_empty());
        assert!(threads_of(HOME).is_empty());
        for refused in [block_on(message_thread(json!({ "thread": "t1", "message": "hi" }), json!({ "session": { "id": "x" } }))), block_on(list_threads(json!({}), json!({ "session": { "id": "x" } })))] {
            assert!(refused.is_err());
        }
    }

    #[test]
    fn a_thread_gets_a_worktree_a_registry_entry_and_a_chat_tab_in_its_repo() {
        let calls = wings();
        let context = coordinator();
        let said = start(json!({ "repo": "SHOP-WEB", "title": "Add a cart badge", "task": "Show the count on the cart icon.", "base": "main" }), context).unwrap();
        assert_eq!(said["branch"], "claude/add-a-cart-badge");
        assert_eq!(said["worktree"], "/work/shop-web.wt/claude-add-a-cart-badge");
        assert_eq!(called(&calls, "createWorktree"), [json!({ "projectId": "/work/shop-web", "branch": "claude/add-a-cart-badge", "base": "main" })]);
        let id = said["thread"].as_str().unwrap();
        let entry = kv::get(&thread_key(HOME, id));
        assert_eq!((entry["title"].as_str(), entry["repo"].as_str(), entry["coordinator"].as_str(), entry["state"].as_str()), (Some("Add a cart badge"), Some("/work/shop-web"), Some(SESSION), Some("starting")));
        let opened = called(&calls, "openView");
        assert_eq!(opened.len(), 1);
        assert_eq!(opened[0]["projectId"], "/work/shop-web");
        assert_eq!(
            opened[0]["args"],
            json!({ "thread": id, "home": HOME, "cwd": "/work/shop-web.wt/claude-add-a-cart-badge", "provider": "claude-code/claude", "prompt": "Show the count on the cart icon.", "relayed": true, "openedBy": SESSION })
        );
        assert_eq!(thread_at("/work/shop-web.wt/claude-add-a-cart-badge/").map(|(found, home, _)| (found, home)), Some((id.to_owned(), HOME.to_owned())));
    }

    #[test]
    fn a_repo_the_project_doesnt_have_is_refused_with_the_ones_it_has_and_a_failed_open_leaves_no_entry() {
        let calls = wings();
        let context = coordinator();
        let why = start(json!({ "repo": "billing", "title": "x", "task": "y" }), context.clone()).unwrap_err();
        assert!(why.contains("Its repos are: shop-web, shop-api."), "{why}");
        assert!(called(&calls, "createWorktree").is_empty());
        host::testing::answer(|method, _| match method {
            "projects" => Ok(json!([{ "id": HOME, "name": "Shop", "path": HOME, "home": { "repos": ["/work/shop-web"] } }])),
            "createWorktree" => Ok(json!({ "path": "/wt" })),
            "openView" => Err("no project".into()),
            _ => Ok(Value::Null),
        });
        assert!(start(json!({ "repo": "/work/shop-web", "title": "x", "task": "y" }), context).unwrap_err().contains("couldn't open"));
        assert!(threads_of(HOME).is_empty());
    }

    #[test]
    fn a_message_goes_to_the_threads_page_or_waits_in_storage_for_it() {
        let calls = wings();
        let context = coordinator();
        kv::set(&thread_key(HOME, "t1"), &json!({ "title": "Web", "session": "s-web", "created": 1 }));
        kv::set(&thread_key(HOME, "t2"), &json!({ "title": "Api", "session": "s-api", "created": 2 }));
        kv::set(&thread_key(HOME, "t3"), &json!({ "title": "New", "session": null, "created": 3 }));
        let send = |thread: &str| block_on(message_thread(json!({ "thread": thread, "message": "Use the new endpoint" }), context.clone())).unwrap();
        assert_eq!(send("t1")["delivered"], true);
        assert_eq!(called(&calls, "tellPage")[0], json!({ "name": "chat:s-web", "message": { "kind": "steer", "text": "Use the new endpoint" }, "write": false }));
        assert_eq!(send("t2")["queued"], true);
        assert_eq!(send("t3")["queued"], true);
        assert_eq!(kv::entries("steer/t2/").len() + kv::entries("steer/t3/").len(), 2);
        assert!(kv::entries("steer/t1/").is_empty());
        assert!(block_on(message_thread(json!({ "thread": "nope", "message": "hi" }), context.clone())).unwrap_err().contains("No thread"));
        let listed = block_on(list_threads(json!({}), context)).unwrap();
        assert_eq!(listed["threads"].as_array().unwrap().iter().map(|thread| thread["thread"].as_str().unwrap()).collect::<Vec<_>>(), ["t1", "t2", "t3"]);
    }

    #[test]
    fn past_sessions_learns_each_threads_session_under_the_project_chat_session_that_started_it() {
        let calls = wings();
        kv::set(&chat_key(HOME, "c2"), &json!({ "id": "c2", "home": HOME, "session": "coord-2", "created": 2 }));
        kv::set(&thread_key(HOME, "t1"), &json!({ "title": "Add a cart badge", "session": "s-1", "coordinator": "coord-1", "created": 1 }));
        kv::set(&thread_key(HOME, "t2"), &json!({ "title": "Saved carts", "session": "s-2", "chat": "c2", "created": 3 }));
        kv::set(&thread_key(HOME, "t3"), &json!({ "title": "Not started", "session": null, "coordinator": "coord-1", "created": 4 }));
        // A thread of a project that was deleted, which `projects` no longer lists.
        kv::set(&thread_key("/home/u/Wings Projects/Gone", "t9"), &json!({ "title": "Old", "session": "s-9", "coordinator": "coord-9", "created": 1 }));
        block_on(publish_now());
        assert_eq!(
            called(&calls, "setSessionParents"),
            [json!({ "sessions": [
                { "session": "s-1", "parent": "coord-1", "title": "Add a cart badge" },
                { "session": "s-2", "parent": "coord-2", "title": "Saved carts" },
            ] })]
        );
    }

    #[test]
    fn the_sidebars_threads_are_rows_of_the_registry_that_reuse_the_coordinators_tab() {
        let mut done = json!({ "title": "API: tests", "state": "idle", "done": true, "created": 3 });
        done["state"] = json!("working");
        let list = vec![
            ("t1".to_owned(), json!({ "title": "Web: column", "state": "working", "created": 1 })),
            ("t2".to_owned(), json!({ "title": "Web: empty state", "state": "blocked", "created": 2 })),
            ("t3".to_owned(), done),
            ("t4".to_owned(), json!({ "title": "API: docs", "state": "idle", "created": 4 })),
        ];
        let rows = section_rows(HOME, &[], &list);
        let rows = rows.as_array().unwrap();
        // Newest first; working and waiting are statuses, a done thread has the done mark and no status.
        assert_eq!(rows.iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(), ["t4", "t3", "t2", "t1"]);
        assert_eq!((rows[3]["status"].as_str(), rows[2]["status"].as_str(), rows[1]["status"].as_str(), rows[1]["icon"].as_str(), rows[0]["status"].as_str()), (Some("working"), Some("waiting"), None, Some("done"), None));
        // Every row opens the coordinator's tab with the args the app opens it with, and selects its thread.
        for row in rows {
            assert_eq!(row["open"], json!({ "view": "chat", "args": { "cwd": HOME, "home": HOME, "provider": "claude-code/claude" } }));
            assert_eq!(row["select"], json!({ "thread": row["id"] }));
        }
        assert_eq!(section_rows(HOME, &[], &[]), Value::Null, "no threads, no section");
        // One project chat that ran, with these threads, is today's look.
        let one = [(FIRST.to_owned(), json!({ "title": "Shop", "created": 1 }))];
        assert_eq!(section_rows(HOME, &one, &list), section_rows(HOME, &[], &list));
    }

    /// The coordinator of the project chat `chat`, in the session `session`.
    fn coordinator_of(session: &str, chat: &str) -> Value {
        kv::set(&coordinator_key(session), &json!({ "home": HOME, "chat": chat }));
        json!({ "session": { "id": session } })
    }

    #[test]
    fn two_project_chats_of_one_home_each_start_list_and_message_only_their_own_threads() {
        let calls = wings();
        let (first, second) = (coordinator_of("s-first", FIRST), coordinator_of("s-second", "c2"));
        let mine = start(json!({ "repo": "shop-web", "title": "Add a cart badge", "task": "Show the count." }), second.clone()).unwrap();
        let mine = mine["thread"].as_str().unwrap().to_owned();
        assert_eq!(kv::get(&thread_key(HOME, &mine))["chat"], "c2");
        // One from before a home had several project chats, whose entry names none: the first's.
        kv::set(&thread_key(HOME, "t-old"), &json!({ "title": "Old work", "session": "s-old", "created": 1 }));
        let listed = |context: &Value| block_on(list_threads(json!({}), context.clone())).unwrap()["threads"].as_array().unwrap().iter().map(|thread| thread["thread"].as_str().unwrap().to_owned()).collect::<Vec<_>>();
        assert_eq!(listed(&first), ["t-old"]);
        assert_eq!(listed(&second), [mine.clone()]);
        let message = |thread: &str, context: &Value| block_on(message_thread(json!({ "thread": thread, "message": "Rebase." }), context.clone()));
        assert!(message(&mine, &first).unwrap_err().contains("No thread"), "another project chat's thread");
        assert!(message("t-old", &second).unwrap_err().contains("No thread"));
        assert_eq!(message("t-old", &first).unwrap()["queued"], true);
        assert!(called(&calls, "tellPage").iter().all(|told| told["name"] == "chat:s-old") && kv::entries(&steer_prefix(&mine)).is_empty(), "a refused message goes nowhere");
    }

    #[test]
    fn with_several_project_chats_the_sidebar_folds_each_ones_threads_under_it() {
        let chats = [(FIRST.to_owned(), json!({ "title": "Saved carts", "created": 1 })), ("c2".to_owned(), json!({ "title": "Order history", "created": 5 })), ("c3".to_owned(), json!({ "created": 9 }))];
        let threads = vec![
            ("t1".to_owned(), json!({ "title": "API: save the cart", "state": "working", "created": 2 })),
            ("t2".to_owned(), json!({ "title": "Web: last order column", "state": "blocked", "chat": "c2", "created": 6 })),
            ("t3".to_owned(), json!({ "title": "Web: saved cart badge", "state": "idle", "chat": FIRST, "created": 7 })),
        ];
        let rows = section_rows(HOME, &chats, &threads);
        let rows = rows.as_array().unwrap();
        let shape: Vec<(&str, &str, Option<&str>)> = rows.iter().map(|row| (row["id"].as_str().unwrap(), row["label"].as_str().unwrap(), row["parent"].as_str())).collect();
        // Newest project chat first, each one's threads newest first under it; one with no title yet reads as a project chat.
        assert_eq!(
            shape,
            [
                ("chat-c3", "Project chat", None),
                ("chat-c2", "Order history", None),
                ("t2", "Web: last order column", Some("chat-c2")),
                ("chat-first", "Saved carts", None),
                ("t3", "Web: saved cart badge", Some("chat-first")),
                ("t1", "API: save the cart", Some("chat-first")),
            ]
        );
        // A project chat's row shows its own tab, and a thread's row that tab with the thread selected.
        assert_eq!(rows[1]["open"]["args"], json!({ "cwd": HOME, "home": HOME, "provider": "claude-code/claude", "chat": "c2" }));
        assert_eq!(rows[1]["select"], Value::Null);
        assert_eq!((&rows[2]["open"]["args"]["chat"], &rows[2]["select"]), (&json!("c2"), &json!({ "thread": "t2" })));
        assert_eq!(rows[3]["open"]["args"], json!({ "cwd": HOME, "home": HOME, "provider": "claude-code/claude" }), "the first opens as Wings opens it with the home");
        assert_eq!(rows[5]["open"], rows[3]["open"]);
        // Threads from before, with a second project chat that ran: the first is listed for them, untitled.
        let rows = section_rows(HOME, &chats[1..2], &threads[..1]);
        let ids: Vec<&str> = rows.as_array().unwrap().iter().map(|row| row["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["chat-c2", "chat-first", "t1"]);
    }

    #[test]
    fn a_home_lists_its_threads_in_the_sidebar_and_a_new_thread_makes_the_section_again() {
        let calls = wings();
        let context = coordinator();
        start(json!({ "repo": "shop-web", "title": "Add a cart badge", "task": "Show the count." }), context).unwrap();
        let sections = called(&calls, "setProjectSection");
        assert_eq!(sections.len(), 1, "{sections:?}");
        assert_eq!((sections[0]["projectId"].as_str(), sections[0]["sectionId"].as_str()), (Some(HOME), Some("threads")));
        assert_eq!(sections[0]["rows"][0]["label"], "Add a cart badge");
        assert_eq!(sections[0]["rows"][0]["status"], "working");
    }

    #[test]
    fn stop_thread_has_the_threads_page_stop_it_or_stops_its_claude_code_by_the_key_the_page_kept() {
        let calls = wings();
        let context = coordinator();
        let stop = |thread: &str, context: &Value| block_on(stop_thread(json!({ "thread": thread }), context.clone()));
        // Its page runs: the page stops its Claude Code and keeps the entry.
        kv::set(&thread_key(HOME, "t1"), &json!({ "title": "Web", "session": "s-web", "run": "k-web", "state": "idle", "created": 1 }));
        assert_eq!(stop("t1", &context).unwrap(), json!({ "stopped": true }));
        assert_eq!(called(&calls, "tellPage"), [json!({ "name": "chat:s-web", "message": { "kind": "stop" }, "write": false })]);
        assert!(called(&calls, "callProvider").is_empty());
        assert_eq!(kv::get(&thread_key(HOME, "t1"))["state"], "idle", "the page's to mark");
        // No page runs, as after Wings restarted: the Claude Code plugin stops the program by its key, and the entry says so.
        kv::set(&thread_key(HOME, "t2"), &json!({ "title": "Api", "session": "s-api", "run": "k-api", "state": "idle", "created": 2 }));
        assert_eq!(stop("t2", &context).unwrap(), json!({ "stopped": true }));
        assert_eq!(called(&calls, "callProvider"), [json!({ "provider": "claude-code/claude", "method": "ext", "params": { "session": "k-api", "name": "stop" } })]);
        let entry = kv::get(&thread_key(HOME, "t2"));
        assert_eq!((&entry["state"], &entry["run"]), (&json!("stopped"), &Value::Null));
        let listed = block_on(list_threads(json!({}), context.clone())).unwrap();
        assert_eq!(listed["threads"][1]["state"], "stopped");
        // Nothing to reach it by, another project chat's thread, or none: refused.
        kv::set(&thread_key(HOME, "t3"), &json!({ "title": "New", "session": null, "state": "starting", "created": 3 }));
        assert!(stop("t3", &context).unwrap_err().contains("no running chat"));
        kv::set(&thread_key(HOME, "t4"), &json!({ "title": "Other", "session": "s-web", "chat": "c2", "created": 4 }));
        assert!(stop("t4", &context).unwrap_err().contains("No thread"));
        assert!(stop("nope", &context).unwrap_err().contains("No thread"));
        assert_eq!(called(&calls, "tellPage").len(), 2, "t1 and t2 are tried, t3 has no page to try and a refused one none");
    }

    #[test]
    fn a_thread_starts_on_the_projects_thread_model_and_list_threads_says_what_each_runs_on() {
        let calls = wings();
        let context = coordinator();
        kv::set(&models_key(HOME), &json!({ "chat": "opus", "threads": "sonnet", "effort": "medium" }));
        let said = start(json!({ "repo": "shop-web", "title": "Add a cart badge", "task": "Show the count." }), context.clone()).unwrap();
        let args = &called(&calls, "openView")[0]["args"];
        assert_eq!((&args["model"], &args["effort"]), (&json!("sonnet"), &json!("medium")));
        // Its page keeps what it runs on in its entry.
        let id = said["thread"].as_str().unwrap();
        let mut entry = kv::get(&thread_key(HOME, id));
        (entry["model"], entry["effort"]) = (json!("Sonnet 5.5"), json!("medium"));
        kv::set(&thread_key(HOME, id), &entry);
        let listed = block_on(list_threads(json!({}), context.clone())).unwrap();
        assert_eq!((&listed["threads"][0]["model"], &listed["threads"][0]["effort"]), (&json!("Sonnet 5.5"), &json!("medium")));
        // With none set, a thread starts on Claude Code's default: no model in its args.
        kv::delete(&models_key(HOME));
        start(json!({ "repo": "shop-api", "title": "Count items", "task": "Add the endpoint." }), context).unwrap();
        let args = &called(&calls, "openView")[1]["args"];
        assert!(args.get("model").is_none() && args.get("effort").is_none(), "{args}");
    }

    #[test]
    fn the_manifest_declares_the_thread_tools() {
        for (name, inputs) in [("start_thread", 4), ("message_thread", 2), ("list_threads", 0), ("stop_thread", 1)] {
            let schema = schema(name);
            assert_eq!(schema["properties"].as_object().unwrap().len(), inputs, "{name}");
            assert_eq!(schema["additionalProperties"], false);
        }
    }
}

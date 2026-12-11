//! A project's threads: the work a coordinator (`coordinator.rs`) hands to a chat in a repo's own worktree. The registry is
//! chat plugin storage with one writer per key: `thread/<home>/<id>` is made by `start_thread` and after that kept by the
//! thread's own page (`thread_mail.rs`), `coordinator/<session>` by the coordinator's page, `mail/...` by the thread and
//! drained by the coordinator, `steer/<thread>/<stamp>` by `message_thread` and drained by the thread's page. The three tools
//! are for a coordinator's session only: one that has no `coordinator/<session>` entry is refused.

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

/// The threads of the home `home`: their ids and registry entries, oldest first.
pub fn threads_of(home: &str) -> Vec<(String, Value)> {
    let prefix = thread_key(home, "");
    let mut threads: Vec<(String, Value)> = kv::entries(&prefix).into_iter().filter_map(|(key, value)| key.strip_prefix(&prefix).filter(|id| !id.contains('/')).map(|id| (id.to_owned(), value))).collect();
    threads.sort_by(|a, b| a.1["created"].as_u64().cmp(&b.1["created"].as_u64()).then_with(|| a.0.cmp(&b.0)));
    threads
}

/// What the sidebar's Threads section under the home `home` lists: its threads, newest first. A click on a row shows the
/// coordinator's own tab, which the app reuses for these args, and hands it `select`, which opens the thread in the pane.
pub fn section_rows(home: &str, threads: &[(String, Value)]) -> Value {
    let args = json!({ "cwd": home, "home": home, "provider": crate::agent_list::PROVIDER });
    let rows: Vec<Value> = threads
        .iter()
        .rev()
        .map(|(id, entry)| {
            let mut row = json!({ "id": id, "label": entry["title"].as_str().unwrap_or("Thread"), "open": { "view": "chat", "args": args }, "select": { "thread": id } });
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
        })
        .collect();
    if rows.is_empty() { Value::Null } else { Value::Array(rows) }
}

/// Makes the Threads section under every home again.
pub async fn publish_now() {
    let Ok(projects) = host::projects().await else { return };
    for home in projects.as_array().into_iter().flatten().filter(|project| project["home"].is_object()) {
        if let Some(id) = home["id"].as_str() {
            drop(host::set_project_section(id, "threads", &section_rows(id, &threads_of(id))).await);
        }
    }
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

/// The home of the coordinator session that makes a call, or why the call is refused.
fn home_of(context: &Value) -> Result<(String, String), String> {
    let session = context["session"]["id"].as_str().filter(|id| !id.is_empty()).ok_or("This tool is for a project's coordinator chat in Wings. The call doesn't come from a Claude Code session.")?;
    let home = kv::get(&coordinator_key(session))["home"].as_str().map(str::to_owned).ok_or("This tool is for a project's coordinator chat in Wings, and this session isn't one.")?;
    Ok((session.to_owned(), home))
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

/// A thread's id: the time in base 36, so no two threads of one project share one.
fn new_id(now: u64) -> String {
    let mut digits = Vec::new();
    let mut rest = now;
    while rest > 0 {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(rest % 36) as usize]);
        rest /= 36;
    }
    digits.reverse();
    format!("t{}", String::from_utf8_lossy(&digits))
}

async fn start_thread(input: Value, context: Value) -> Result<Value, String> {
    let (session, home) = home_of(&context)?;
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
        &json!({ "id": id, "home": home, "title": title, "repo": repo, "worktree": worktree, "branch": branch, "session": null, "coordinator": session, "created": now, "state": "starting", "pr": null, "done": false }),
    );
    publish_now().await;
    let args = json!({ "thread": id, "home": home, "cwd": worktree, "provider": crate::agent_list::PROVIDER, "prompt": task, "relayed": true, "openedBy": session });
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
    let (_, home) = home_of(&context)?;
    let (Some(thread), Some(message)) = (text(&input, "thread"), text(&input, "message")) else {
        return Err("Give thread and message.".into());
    };
    Ok(match steer_thread(&home, &thread, &message, false).await? {
        true => json!({ "delivered": true }),
        false => json!({ "delivered": false, "queued": true }),
    })
}

async fn list_threads(_: Value, context: Value) -> Result<Value, String> {
    let (_, home) = home_of(&context)?;
    let list: Vec<Value> = threads_of(&home)
        .into_iter()
        .map(|(id, entry)| json!({ "thread": id, "title": entry["title"], "repo": entry["repo"], "branch": entry["branch"], "worktree": entry["worktree"], "state": entry["state"], "pr": entry["pr"], "done": entry["done"] }))
        .collect();
    Ok(json!({ "threads": list }))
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
    fn the_sidebars_threads_are_rows_of_the_registry_that_reuse_the_coordinators_tab() {
        let mut done = json!({ "title": "API: tests", "state": "idle", "done": true, "created": 3 });
        done["state"] = json!("working");
        let list = vec![
            ("t1".to_owned(), json!({ "title": "Web: column", "state": "working", "created": 1 })),
            ("t2".to_owned(), json!({ "title": "Web: empty state", "state": "blocked", "created": 2 })),
            ("t3".to_owned(), done),
            ("t4".to_owned(), json!({ "title": "API: docs", "state": "idle", "created": 4 })),
        ];
        let rows = section_rows(HOME, &list);
        let rows = rows.as_array().unwrap();
        // Newest first; working and waiting are statuses, a done thread has the done mark and no status.
        assert_eq!(rows.iter().map(|row| row["id"].as_str().unwrap()).collect::<Vec<_>>(), ["t4", "t3", "t2", "t1"]);
        assert_eq!((rows[3]["status"].as_str(), rows[2]["status"].as_str(), rows[1]["status"].as_str(), rows[1]["icon"].as_str(), rows[0]["status"].as_str()), (Some("working"), Some("waiting"), None, Some("done"), None));
        // Every row opens the coordinator's tab with the args the app opens it with, and selects its thread.
        for row in rows {
            assert_eq!(row["open"], json!({ "view": "chat", "args": { "cwd": HOME, "home": HOME, "provider": "claude-code/claude" } }));
            assert_eq!(row["select"], json!({ "thread": row["id"] }));
        }
        assert_eq!(section_rows(HOME, &[]), Value::Null, "no threads, no section");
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
    fn the_manifest_declares_the_three_tools() {
        for (name, inputs) in [("start_thread", 4), ("message_thread", 2), ("list_threads", 0)] {
            let schema = schema(name);
            assert_eq!(schema["properties"].as_object().unwrap().len(), inputs, "{name}");
            assert_eq!(schema["additionalProperties"], false);
        }
    }
}

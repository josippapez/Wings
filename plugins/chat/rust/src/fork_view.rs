//! The buttons and the dialog of `fork.rs`, and what they do: Fork in the header, Fork from here beside each of your
//! messages with its confirmation, and the folders you added in the side panel, each with a Remove. Each restart answers one
//! click or key.

use wings_plugin::{
    format::truncate,
    host, task,
    ui::{self, Node, card, dialog as panel, icon, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat, State},
    fork::{Launch, add, normalized, resolve},
    rewind_view,
    session::{Item, Row},
};

/// Lucide's `git-fork`, in a 24-point box.
pub(crate) const FORK: [&str; 5] = [
    "M9 18a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
    "M3 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
    "M15 6a3 3 0 1 0 6 0a3 3 0 1 0-6 0",
    "M18 9v2c0 .6-.4 1-1 1H7c-.6 0-1-.4-1-1V9",
    "M12 12v3",
];
const CLOSE: &str = "M3.5 3.5l7 7M10.5 3.5l-7 7";
const WIDTH: u32 = 520;

/// The "…" menu's Fork row, once there is a session to copy. It waits while Claude works: the copy starts Claude Code
/// again, which would end the turn.
pub fn menu_item(c: &Chat) -> Option<Node> {
    (c.session.id.is_some() && c.state == State::Running).then(|| {
        crate::view::menu_item("Fork session", ask_fork)
            .prop("title", "Fork: go on in a copy of this session, and leave this one as it is")
            .prop("disabled", c.session.working)
    })
}

/// The buttons beside your message at `at`: Rewind and Fork from here, each once Claude Code knows the message by a uuid.
pub fn message_actions(at: usize, c: &Chat) -> Option<Node> {
    let rewind = rewind_view::button(at, c);
    let forking = c.session.prompts.iter().find(|prompt| prompt.at == at).filter(|_| c.session.id.is_some() && c.state == State::Running).map(|prompt| {
        let uuid = prompt.uuid.clone();
        ui::button("", "ghost", false, move || ask_fork_from(&uuid))
            .prop("size", "icon-sm")
            .prop("label", "Fork from here")
            .prop("title", "Fork from here: a copy of this session as it was before this message")
            .prop("disabled", c.session.working)
            .child(icon(24, 2.0, &FORK).prop("size", 14))
    });
    match (rewind, forking) {
        (None, None) => None,
        (rewind, forking) => Some(row().prop("gap", "xs").prop("align", "center").maybe(rewind).maybe(forking)),
    }
}

/// Fork from here and Rewind to here under Claude's answer at `at`: they go back to before your next message, as its own
/// buttons do. Under the newest answer, Fork from here copies the session as it is, and nothing after it is to rewind.
pub fn answer_actions(at: usize, c: &Chat) -> Option<Node> {
    let next = c.session.rows_in(at + 1..).find_map(|(n, row)| matches!(row, Row::Message { .. }).then_some(n));
    let ready = c.session.id.is_some() && c.state == State::Running;
    let fork = |title: &str, on_click: Box<dyn Fn()>| {
        ui::button("", "ghost", false, move || on_click())
            .prop("size", "icon-sm")
            .prop("label", "Fork from here")
            .prop("title", title)
            .prop("disabled", c.session.working)
            .child(icon(24, 2.0, &FORK).prop("size", 14))
    };
    let forking = match next {
        None => ready.then(|| fork("Fork from here: a copy of this session as it is", Box::new(ask_fork))),
        Some(next) => c.session.prompts.iter().find(|prompt| prompt.at == next).filter(|_| ready).map(|prompt| {
            let uuid = prompt.uuid.clone();
            fork("Fork from here: a copy of this session up to this answer", Box::new(move || ask_fork_from(&uuid)))
        }),
    };
    let rewind = next.and_then(|next| rewind_view::button(next, c)).map(|button| button.prop("label", "Rewind to here").prop("title", "Rewind to here: go back to before your next message"));
    match (forking, rewind) {
        (None, None) => None,
        (forking, rewind) => Some(row().prop("gap", "xs").prop("align", "center").maybe(forking).maybe(rewind)),
    }
}

/// Cancel and Fork, under what a dialog says.
fn buttons(c: &Chat, cancel: fn(), fork: fn()) -> Node {
    row()
        .prop("gap", "s")
        .prop("wrap", true)
        .prop("justify", "end")
        .prop("align", "center")
        .child(ui::button("Cancel", "ghost", false, cancel))
        .child(ui::button("Fork", "default", false, fork).prop("disabled", c.session.working))
}

/// The dialog that asks before the header's Fork copies the whole session, while it is open.
pub fn header_dialog(c: &Chat) -> Option<Node> {
    c.fork_ask.then(|| {
        panel("Fork this session", WIDTH, close_ask)
            .child(muted("A fork is a new session that starts with this whole conversation, so you can take it another way.").prop("size", "small"))
            .child(muted("This one stays as it is, in Past sessions. Your files stay as they are.").prop("size", "small"))
            .child(buttons(c, close_ask, fork))
    })
}

/// The dialog that asks before forking before a message, while it is open.
pub fn dialog(c: &Chat) -> Option<Node> {
    let uuid = c.fork_from.as_deref()?;
    let said = c.session.prompts.iter().find(|prompt| prompt.uuid == uuid).and_then(|prompt| match c.session.row_at(prompt.at) {
        Some(Row::Message { said, .. }) => Some(said.trim()),
        _ => None,
    });
    let said = match said {
        Some(said) if !said.is_empty() => text(truncate(said, 600)),
        _ => muted("A message of pictures only"),
    };
    let actions = buttons(c, close_fork_from, fork_from);
    Some(
        panel("Fork from here", WIDTH, close_fork_from)
            .child(muted("Start a new chat from this session as it was before this message of yours:").prop("size", "small"))
            .child(card().child(said))
            .child(muted("The new chat has the conversation up to there, and this message goes back in the box to edit. This session stays as it is, in Past sessions. Your files stay as they are.").prop("size", "small"))
            .child(actions),
    )
}

/// The folders you added with /add-dir, each with a Remove, none when there are none.
pub fn folders(c: &Chat) -> Option<Node> {
    if c.dirs.is_empty() {
        return None;
    }
    let rows = c.dirs.iter().map(|dir| {
        let remove = dir.clone();
        let shown = shown_path(&c.cwd, dir);
        row()
            .prop("gap", "xs")
            .prop("align", "center")
            .key(dir.as_str())
            .child(stack().prop("grow", true).child(crate::view::inset(text(shown).prop("size", "small").prop("truncate", true).prop("title", dir.as_str()))))
            .child(
                ui::button("", "ghost", false, move || remove_dir(&remove))
                    .prop("size", "icon-sm")
                    .prop("label", "Remove folder")
                    .prop("title", "Remove this folder")
                    .prop("disabled", c.session.working)
                    .child(icon(14, 2.0, &[CLOSE])),
            )
    });
    Some(crate::view::fold(c, "folders", "Folders", rows))
}

/// A folder as it reads best: under the chat's folder, its path from there; else with the home folder as "~". The plugin
/// can't ask for the home folder, so it is the first two parts of a path under /Users or /home.
pub(crate) fn shown_path(cwd: &str, dir: &str) -> String {
    let inside = crate::edits::relative(cwd, dir);
    if inside != dir && !inside.is_empty() {
        return inside.to_owned();
    }
    let parts: Vec<&str> = dir.split('/').collect();
    match parts.as_slice() {
        ["", "Users" | "home", user, rest @ ..] if !user.is_empty() => match rest.is_empty() {
            true => "~".to_owned(),
            false => format!("~/{}", rest.join("/")),
        },
        _ => dir.to_owned(),
    }
}

/// Why the chat can't start Claude Code again now, or None. A turn that runs would be lost, so it waits.
pub fn busy(c: &Chat) -> Option<&'static str> {
    if c.session.working {
        Some("Claude is working. Do that when its turn has ended.")
    } else if c.state != State::Running {
        Some("Claude Code isn't running in this chat.")
    } else {
        None
    }
}

/// Tells you in the conversation why something didn't happen.
fn say(why: impl Into<String>) {
    let why = why.into();
    chat::with(|c| c.session.say(Item::Error(why)));
}

/// Asks before the header's Fork copies the session.
pub fn ask_fork() {
    chat::with(|c| c.fork_ask = true);
}

pub fn close_ask() {
    chat::with(|c| c.fork_ask = false);
}

/// Starts the session again as a copy of itself, under a new id, from the dialog's Fork button.
pub fn fork() {
    let started = chat::with(|c| {
        c.fork_ask = false;
        if chat::in_use(c) {
            if let Some(id) = c.session.id.clone() {
                return Some(Err(chat::fork_beside(c, &id, None)));
            }
        }
        if let Some(why) = busy(c) {
            c.session.say(Item::Error(why.into()));
            return None;
        }
        c.session.id.clone().map(Ok)
    });
    match started {
        Some(Ok(id)) => chat::launch_with(Some(id), Launch { fork: true, before: None }),
        Some(Err(args)) => chat::open_beside(&args),
        None => {}
    }
}

/// Asks before forking before the message `uuid`, from the button beside it.
pub fn ask_fork_from(uuid: &str) {
    chat::with(|c| c.fork_from = Some(uuid.to_owned()));
}

pub fn close_fork_from() {
    chat::with(|c| c.fork_from = None);
}

/// Forks before the message the dialog is about: a copy of the session without it and what followed, which the box gets
/// back to edit. The original stays as it was.
pub fn fork_from() {
    let started = chat::with(|c| {
        let uuid = c.fork_from.take()?;
        if chat::in_use(c) {
            if let Some(id) = c.session.id.clone() {
                return Some(Err(chat::fork_beside(c, &id, Some(&uuid))));
            }
        }
        if let Some(why) = busy(c) {
            c.session.say(Item::Error(why.into()));
            return None;
        }
        Some(Ok((c.session.id.clone()?, uuid)))
    });
    match started {
        Some(Ok((id, uuid))) => chat::launch_with(Some(id), Launch { fork: true, before: Some(uuid) }),
        Some(Err(args)) => chat::open_beside(&args),
        None => {}
    }
}

/// `/add-dir <path>`, from your Enter: checks the folder is there, then goes on with the same session with Claude Code
/// let into it. Claude Code takes any path for `--add-dir` and says nothing of one that isn't there.
pub fn add_dir(path: String) {
    let (cwd, blocked) = chat::with(|c| (c.cwd.clone(), busy(c)));
    if let Some(why) = blocked {
        return say(why);
    }
    if path.is_empty() {
        return say("Say which folder: /add-dir <path>");
    }
    let dir = resolve(&cwd, &path);
    task::spawn(async move {
        match host::exec_in(&cwd, "test", &["-d", dir.as_str()]).await {
            Ok(out) if out["code"] == 0 => restart_with(|c| {
                add(&mut c.dirs, dir.clone());
                c.draft.clear();
            }),
            Ok(_) => say(format!("{dir} isn't a folder.")),
            Err(error) => say(format!("Couldn't check {dir}: {error}")),
        }
    });
}

/// `/cd <path>`, from your Enter: moves the chat to the folder and goes on with the same session there, as Claude Code's
/// terminal `/cd` does; `claude -p` answers it "isn't available in this environment". Claude Code finds a session from any
/// folder by its id, so it is started again in the folder with `--resume`, which loads that folder's CLAUDE.md, settings and
/// skills, and asks to trust it when it isn't yet. The check runs in the folder itself, which Wings allows only for a folder
/// of one of your projects, the folders a chat can run in, so one it wouldn't start in is told about before anything stops.
pub fn cd(path: String) {
    let (cwd, blocked) = chat::with(|c| (c.cwd.clone(), busy(c)));
    if let Some(why) = blocked {
        return say(why);
    }
    if path.is_empty() {
        return say("Say which folder: /cd <path>");
    }
    let dir = normalized(&resolve(&cwd, &path));
    if dir == cwd.trim_end_matches('/') || dir == cwd {
        return say(format!("This chat is in {dir} already."));
    }
    task::spawn(async move {
        match host::exec_in(&dir, "test", &["-d", dir.as_str()]).await {
            Ok(out) if out["code"] == 0 => restart_with(|c| {
                c.folder = wings_plugin::format::basename(&dir).to_owned();
                c.cwd = dir.clone();
                c.branch = None;
                c.draft.clear();
            }),
            Ok(_) => say(format!("{dir} isn't a folder.")),
            Err(error) => say(format!("Couldn't move to {dir}: {error}")),
        }
    });
}

/// Takes a folder back out, from its Remove button, and goes on with the same session.
pub fn remove_dir(dir: &str) {
    if let Some(why) = chat::with(|c| busy(c)) {
        return say(why);
    }
    restart_with(|c| c.dirs.retain(|kept| kept != dir));
}

/// Starts Claude Code again on the same session, from /restart or the MCP dialog: it reads the MCP servers in its settings only
/// as it starts, and its reload applies plugins only. Also when it isn't running, which a restart is the cure for.
pub fn restart() {
    let resume = chat::with(|c| {
        if c.session.working {
            c.session.say(Item::Error("Claude is working. Restart when its turn has ended.".into()));
            return None;
        }
        c.draft.clear();
        Some(c.session.id.clone())
    });
    if let Some(resume) = resume {
        chat::launch_with(resume, Launch::default());
    }
}

/// Changes the folders and starts Claude Code again on the same session, unless a turn began since the check.
fn restart_with(change: impl FnOnce(&mut Chat)) {
    let resume = chat::with(|c| {
        if let Some(why) = busy(c) {
            c.session.say(Item::Error(why.into()));
            return None;
        }
        change(c);
        Some(c.session.id.clone())
    });
    if let Some(resume) = resume {
        chat::launch_with(resume, Launch::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::{Value, json};
    use std::{cell::RefCell, rc::Rc};

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    /// Wings as `/cd` asks it: `test -d` says yes for the folders in `exist` and Wings refuses any folder outside `projects`.
    fn wings(exist: &'static [&'static str], projects: &'static str) -> Calls {
        let calls = Calls::default();
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if let Some(answer) = crate::link::testing::answer(method, params) {
                return Ok(answer);
            }
            match (method, params["program"].as_str()) {
                ("exec", Some("test")) => {
                    let dir = params["cwd"].as_str().unwrap_or_default();
                    if !dir.starts_with(projects) {
                        return Err(format!("{dir} isn't inside any of your Wings projects"));
                    }
                    Ok(json!({ "code": i32::from(!exist.contains(&dir)), "stdout": "", "stderr": "" }))
                }
                _ => Ok(Value::Null),
            }
        });
        calls
    }

    fn running() {
        chat::with(|c| {
            c.cwd = "/work/shop".into();
            c.folder = "shop".into();
            c.branch = Some("main".into());
            c.state = State::Running;
            c.session = crate::session::Session::default();
            c.session.id = Some("abc".into());
            c.draft = "/cd ../api".into();
        });
    }

    fn errors() -> Vec<String> {
        chat::with(|c| c.session.items.iter().filter_map(|item| if let Item::Error(said) = item { Some(said.clone()) } else { None }).collect())
    }

    fn spawned(calls: &Calls) -> Vec<Value> {
        crate::link::testing::spawned(&calls.borrow())
    }

    #[test]
    fn cd_goes_on_with_the_same_session_in_the_other_folder() {
        let calls = wings(&["/work/api"], "/work");
        running();
        chat::send();
        task::block_on(async {});
        // Claude Code starts again in the folder, resuming the session, with the folder's own CLAUDE.md and settings.
        let started = spawned(&calls);
        assert_eq!(started.len(), 1, "{:?}", calls.borrow());
        assert_eq!(started[0]["folder"], "/work/api");
        assert!(started[0]["flags"].as_array().unwrap().iter().any(|arg| arg == "--resume=abc"), "{}", started[0]["flags"]);
        assert_eq!(chat::with(|c| (c.cwd.clone(), c.folder.clone(), c.branch.clone(), c.draft.clone())), ("/work/api".to_owned(), "api".to_owned(), None, String::new()));
        assert!(errors().is_empty(), "{:?}", errors());
        // The tab keeps the folder for when it opens again.
        let saved = calls.borrow().iter().rev().find(|(method, _)| method == "setTabState").map(|(_, params)| params.clone()).unwrap();
        assert_eq!((saved["state"]["cwd"].as_str(), saved["state"]["sessionId"].as_str()), (Some("/work/api"), Some("abc")));
    }

    #[test]
    fn cd_says_why_when_it_cant_move_and_nothing_restarts() {
        for (draft, said) in [
            ("/cd /work/missing", "/work/missing isn't a folder."),
            ("/cd /elsewhere", "Couldn't move to /elsewhere: /elsewhere isn't inside any of your Wings projects"),
            ("/cd .", "This chat is in /work/shop already."),
            ("/cd ../shop/", "This chat is in /work/shop already."),
        ] {
            let calls = wings(&["/work/api"], "/work");
            running();
            chat::with(|c| c.draft = draft.into());
            chat::send();
            task::block_on(async {});
            assert!(spawned(&calls).is_empty(), "{draft}");
            assert_eq!(errors(), [said], "{draft}");
            assert_eq!(chat::with(|c| c.cwd.clone()), "/work/shop");
        }
        let calls = wings(&["/work/api"], "/work");
        running();
        chat::with(|c| c.draft = "/cd".into());
        chat::send();
        assert_eq!(errors(), ["Say which folder: /cd <path>"]);
        // While Claude works the turn would be lost, so it waits.
        running();
        chat::with(|c| c.session.working = true);
        chat::send();
        task::block_on(async {});
        assert!(spawned(&calls).is_empty() && errors().last().unwrap().starts_with("Claude is working"));
    }

    /// Claude Code reads the MCP servers in its settings only as it starts, and a chat closed and opened again within a minute
    /// follows the same Claude Code, so a server added since never loaded. /restart starts it again on the same session.
    #[test]
    fn restart_starts_claude_code_again_on_the_same_session() {
        let calls = wings(&[], "/work");
        running();
        chat::with(|c| c.draft = "/restart".into());
        chat::send();
        task::block_on(async {});
        let started = spawned(&calls);
        assert_eq!(started.len(), 1, "{:?}", calls.borrow());
        assert_eq!(started[0]["folder"], "/work/shop");
        assert!(started[0]["flags"].as_array().unwrap().iter().any(|arg| arg == "--resume=abc"), "{}", started[0]["flags"]);
        assert_eq!(chat::with(|c| c.draft.clone()), "");
        assert!(errors().is_empty(), "{:?}", errors());
        // While Claude works the turn would be lost, so it waits.
        let calls = wings(&[], "/work");
        running();
        chat::with(|c| {
            c.session.working = true;
            c.draft = "/restart".into();
        });
        chat::send();
        task::block_on(async {});
        assert!(spawned(&calls).is_empty() && errors().last().unwrap().starts_with("Claude is working"), "{:?}", errors());
    }

    #[test]
    fn a_folder_shows_from_the_chats_folder_or_with_the_home_folder_as_a_tilde() {
        assert_eq!(shown_path("/Users/me/shop", "/Users/me/shop/docs/api"), "docs/api");
        assert_eq!(shown_path("/Users/me/shop", "/Users/me/other/lib"), "~/other/lib");
        assert_eq!(shown_path("/home/me/shop", "/home/me"), "~");
        assert_eq!(shown_path("/Users/me/shop", "/private/tmp/x"), "/private/tmp/x");
    }
}

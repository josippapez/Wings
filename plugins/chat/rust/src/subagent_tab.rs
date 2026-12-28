//! A subagent's page (`subagents.rs`): a tab of the chat view opened with a subagent in its args, or Wings' right sidebar,
//! which the chat tells which subagent to show (`show`). It shows the subagent's conversation, read from its transcript as
//! it opens and then from the lines its chat passes on, and its message box has the chat send what you type to the
//! subagent. What it shows is `subagent_view.rs`.

use std::cell::RefCell;

use serde_json::Value;
use wings_plugin::{host, pages, task};

use crate::{
    chat, live_output, prefs,
    session::{Output, Session},
    subagents::{self, Heard, Sent},
};

/// How many of the transcript's newest entries the tab reads as it opens, and how much of each string of them: as many as
/// the host gives and the cut the chat's own history is read with, so a long subagent's whole run shows.
const HISTORY: u32 = 10_000;

#[derive(Debug, Default)]
pub struct Tab {
    pub session: String,
    pub agent: String,
    /// What the subagent is for, as its call said: the tab's name.
    pub title: String,
    pub heard: Heard,
    /// Why its transcript couldn't be read.
    pub error: Option<String>,
    /// Whether the chat this subagent belongs to is open, once the page has heard which pages are.
    pub chat_open: Option<bool>,
    /// What the chat last said of the subagent and of itself (`subagents::state_of`), null until it has.
    pub state: Value,
    /// Why the last message didn't go.
    pub refused: Option<String>,
    /// What you sent from here that hasn't reached the subagent yet, shown at the end as on its way: it leaves once the chat
    /// passes it on, or the transcript shows it (`Heard`).
    pub sent: Vec<Sent>,
    /// This is the sidebar, which shows one subagent at a time and none (an empty `session`) until the chat says which.
    pub sidebar: bool,
    /// The names the plugin's pages have, to tell whether the chat is open when the subagent changes.
    pub names: Vec<String>,
}

impl Tab {
    /// Why the message box can't send now (`subagents::closed_because`).
    pub fn closed(&self) -> Option<Option<&'static str>> {
        subagents::closed_because(self.chat_open, self.state["ready"].as_bool())
    }

    /// Whether the chat can read what a running command of the subagent prints.
    pub fn asks(&self) -> bool {
        self.closed().is_none() && self.state["running"] == true
    }
}

thread_local! {
    static TAB: RefCell<Option<Tab>> = const { RefCell::new(None) };
}

/// What `read` makes of the tab, while the page is one.
pub fn with<T>(read: impl FnOnce(&Tab) -> T) -> Option<T> {
    TAB.with(|tab| tab.borrow().as_ref().map(read))
}

fn change(change: impl FnOnce(&mut Tab)) {
    TAB.with(|tab| {
        if let Some(tab) = tab.borrow_mut().as_mut() {
            change(tab);
        }
    });
}

/// Hears into the subagent's conversation, which is the page's session.
fn hear(hear: impl FnOnce(&mut Tab, &mut Session)) {
    TAB.with(|tab| {
        if let Some(tab) = tab.borrow_mut().as_mut() {
            chat::with(|c| {
                c.session.now = host::now() as u64;
                hear(tab, &mut c.session);
            });
        }
    });
}

/// Runs the page as a subagent's tab when its tab was opened for one, and says whether it was.
pub fn start() -> bool {
    let Some(args) = host::view_args() else {
        return false;
    };
    let opened = &args["subagent"];
    let (Some(session), Some(agent)) = (opened["session"].as_str(), opened["agent"].as_str().filter(|agent| subagents::is_agent_id(agent))) else {
        return false;
    };
    let title = opened["title"].as_str().filter(|title| !title.trim().is_empty()).unwrap_or("Subagent").to_owned();
    TAB.with(|tab| *tab.borrow_mut() = Some(Tab { session: session.to_owned(), agent: agent.to_owned(), title: title.clone(), ..Tab::default() }));
    begin();
    drop(host::set_tab_title(Some(&title)));
    drop(pages::name(Some(&subagents::tab_page(session, agent))));
    load();
    true
}

/// Runs the page as Wings' sidebar for a subagent: empty until the chat's `show` says which subagent.
pub fn start_sidebar() {
    TAB.with(|tab| *tab.borrow_mut() = Some(Tab { title: "Subagent".into(), sidebar: true, ..Tab::default() }));
    begin();
    drop(pages::name(Some(subagents::SIDE_IDLE)));
}

/// What a subagent's tab and the sidebar both do as they start.
fn begin() {
    wings_plugin::run_filled(crate::subagent_view::view);
    wings_plugin::markdown::set_link_hook(chat::hook_link);
    chat::with(|c| {
        c.detailed = prefs::detailed().get();
        c.show_thinking = prefs::thinking().get();
        c.text_scale = prefs::scale_of(&prefs::text_size().get());
        c.wrap_code = prefs::wrap_code().get();
    });
    prefs::text_size().on_change(|size| chat::with(|c| c.text_scale = prefs::scale_of(size)));
    prefs::wrap_code().on_change(|wrap| chat::with(|c| c.wrap_code = *wrap));
    crate::folds::follow();
    pages::on_names(|names| {
        change(|tab| {
            tab.names = names.to_vec();
            tab.chat_open = (!tab.session.is_empty()).then(|| names.contains(&subagents::chat_page(&tab.session)));
        });
        live_output::follow();
    });
    host::on_focus(|_| live_output::follow());
    pages::on_told(|message, _, _| told(message));
}

/// The sidebar is told to show a subagent: its conversation in place of the last one's, read from its transcript, under the
/// name the chat feeds it by. A message that isn't a subagent of a session is ignored.
fn show(message: &Value) {
    let (Some(session), Some(agent)) = (message["session"].as_str().filter(|session| !session.is_empty()), message["agent"].as_str().filter(|agent| subagents::is_agent_id(agent))) else {
        return;
    };
    let title = message["title"].as_str().filter(|title| !title.trim().is_empty()).unwrap_or("Subagent").to_owned();
    let same = with(|tab| tab.sidebar && tab.session == session && tab.agent == agent).unwrap_or(false);
    if same {
        return;
    }
    switch(session, agent, &title);
    drop(pages::name(Some(&subagents::side_page(session, agent))));
    load();
}

/// The page shows `agent` of `session` from the start: nothing heard, the draft kept.
fn switch(session: &str, agent: &str, title: &str) {
    chat::with(|c| c.session = Session::default());
    TAB.with(|tab| {
        if let Some(tab) = tab.borrow_mut().as_mut() {
            let names = std::mem::take(&mut tab.names);
            let chat_open = Some(names.contains(&subagents::chat_page(session)));
            *tab = Tab { session: session.to_owned(), agent: agent.to_owned(), title: title.to_owned(), sidebar: true, names, chat_open, ..Tab::default() };
        }
    });
}

/// The sidebar's pop-out button: the chat opens the subagent as a tab after its own, and the sidebar closes, as it would
/// only say that no subagent is open beside the tab that shows it.
pub fn pop_out() {
    let Some((session, agent, title)) = with(|tab| (tab.session.clone(), tab.agent.clone(), tab.title.clone())).filter(|(session, ..)| !session.is_empty()) else {
        return;
    };
    drop(pages::tell(&subagents::chat_page(&session), &subagents::pop_message(&agent, &title), false));
    drop(host::close_view(subagents::SIDEBAR));
}

/// Reads the subagent's transcript, then what the chat passed on while it was read.
fn load() {
    let Some((session, agent)) = with(|tab| (tab.session.clone(), tab.agent.clone())) else {
        return;
    };
    task::spawn(async move {
        let read = host::subagent_transcript_cut(&session, &agent, &subagents::KINDS, HISTORY, chat::HISTORY_CUT).await;
        // A subagent that has only just started may have no transcript yet: what the chat passes on still shows.
        let entries = match read {
            Ok(entries) => entries.as_array().cloned().unwrap_or_default(),
            Err(error) => {
                change(|tab| tab.error = Some(error));
                Vec::new()
            }
        };
        hear(|tab, session| tab.heard.load(&entries, session, &mut tab.sent));
        live_output::follow();
    });
}

/// What the chat tells the tab: a line of the subagent's, how it stands, what its running command has printed, or that a
/// line was too long to pass on.
fn told(message: &Value) {
    match message["kind"].as_str() {
        Some("line") => {
            let line = message["line"].clone();
            hear(|tab, session| tab.heard.line(line, session, &mut tab.sent));
            live_output::follow();
        }
        Some("show") => show(message),
        Some("state") => {
            change(|tab| tab.state = message.clone());
            live_output::follow();
        }
        Some("printed") => {
            let output = Output {
                text: message["text"].as_str().unwrap_or_default().to_owned(),
                bytes: message["bytes"].as_u64().unwrap_or_default(),
                truncated: message["truncated"] == true,
            };
            chat::with(|c| c.session.keep_printed(message["call"].as_str().unwrap_or_default(), output));
        }
        Some("refused") => {
            let sent = with(|tab| tab.sent.iter().position(|sent| message["told"] == sent.told.as_str())).flatten();
            let why = message["why"].as_str().unwrap_or_default().to_owned();
            if let Some(at) = sent {
                take_back(at, why);
            }
        }
        Some("reload") => {
            chat::with(|c| c.session = Session::default());
            change(|tab| {
                tab.heard = Heard::default();
                tab.error = None;
            });
            load();
        }
        _ => {}
    }
}

/// Enter in the message box, or its Send button: the chat sends what you typed to the subagent. Your key or
/// click goes along to the chat, which may then write once.
pub fn send() {
    let Some((session, agent, title, open)) = with(|tab| (tab.session.clone(), tab.agent.clone(), tab.title.clone(), tab.closed().is_none())) else {
        return;
    };
    let said = chat::with(|c| c.draft.trim().to_owned());
    if said.is_empty() || !open {
        return;
    }
    let images = chat::with(|c| c.images.clone());
    chat::with(|c| {
        c.draft.clear();
        c.images.clear();
        c.image_note = None;
    });
    change(|tab| tab.refused = None);
    // The subagent opens a picture from a file, so each one is saved first (`host::save_image`) and its path goes along. That
    // takes a moment, well within the few seconds Wings lets a click's write wait. With none, it goes at once.
    let saved: Vec<_> = images.iter().map(|(_, data)| host::save_image(data)).collect();
    let pictures: Vec<String> = images.iter().map(|(_, data)| crate::images::keep(data)).collect();
    crate::images::flush();
    let words = said.clone();
    // On its way before the chat is told: the subagent may have it before the answer to `tell` comes back.
    let tell = move |paths: &[String], images| {
        let sent = Sent { told: subagents::with_pictures(&said, paths), said, pictures, images };
        let told = pages::tell(&subagents::chat_page(&session), &subagents::send_message_with_pictures(&agent, &title, &sent.said, paths), true);
        let at = sent.told.clone();
        change(|tab| tab.sent.push(sent));
        async move {
            if let Err(error) = told.await
                && let Some(at) = with(|tab| tab.sent.iter().rposition(|sent| sent.told == at)).flatten()
            {
                take_back(at, error);
            }
        }
    };
    if saved.is_empty() {
        return task::spawn(tell(&[], images));
    }
    task::spawn(async move {
        let mut paths = Vec::new();
        for saving in saved {
            match saving.await {
                Ok(path) => paths.extend(path.as_str().map(str::to_owned)),
                Err(error) => return put_back(words, images, format!("Couldn't save the pictures to pass them on: {error}")),
            }
        }
        tell(&paths, images).await;
    });
}

/// The message `at` of the ones on their way back in the box, as the subagent didn't get it.
fn take_back(at: usize, why: String) {
    let mut taken = None;
    change(|tab| taken = Some(tab.sent.remove(at)));
    if let Some(sent) = taken {
        put_back(sent.said, sent.images, why);
    }
}

/// Back in the box, to send again, when what you typed couldn't be passed on.
fn put_back(said: String, images: Vec<(String, String)>, error: String) {
    chat::with(|c| {
        if c.draft.is_empty() && c.images.is_empty() {
            c.draft = said;
            c.images = images;
        }
    });
    change(|tab| tab.refused = Some(error));
}

/// Adds the pictures you pick in the system's file picker. Wings opens it only on your click.
pub fn attach() {
    let picked = host::pick_images(true);
    task::spawn(async move {
        match picked.await {
            Ok(picked) => chat::add_picked(picked),
            Err(error) => change(|tab| tab.refused = Some(format!("Couldn't attach pictures: {error}"))),
        }
    });
}

/// The tab's way back: the chat's tab, in front.
pub fn back() {
    if let Some(session) = with(|tab| tab.session.clone()) {
        drop(pages::show(&subagents::chat_page(&session)));
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::json;

    use super::*;

    fn record() -> Rc<RefCell<Vec<(String, Value)>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        calls
    }

    fn named(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Option<String> {
        calls.borrow().iter().rev().find(|(method, _)| method == "namePage").and_then(|(_, params)| params["name"].as_str().map(str::to_owned))
    }

    fn tells(calls: &Rc<RefCell<Vec<(String, Value)>>>) -> Vec<Value> {
        calls.borrow().iter().filter(|(method, _)| method == "tellPage").map(|(_, params)| params.clone()).collect()
    }

    #[test]
    fn the_sidebar_is_empty_until_told_shows_the_subagent_it_is_told_and_switches_to_the_next() {
        let calls = record();
        start_sidebar();
        assert_eq!(named(&calls).as_deref(), Some("subagent-side"));
        assert_eq!(with(|tab| tab.session.is_empty() && tab.sidebar), Some(true));
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        assert_eq!(with(|tab| (tab.agent.clone(), tab.title.clone())), Some(("a1b2c3d4e5f60718a".into(), "count lines".into())));
        assert_eq!(named(&calls).as_deref(), Some("subagent-side:s1:a1b2c3d4e5f60718a"));
        // What the first printed is in the page's conversation; the second subagent's starts again without it.
        chat::with(|c| c.session.items.push(crate::session::Item::Text("one".into())));
        told(&subagents::show_message("s1", "b2c3d4e5f60718a9b", "count words"));
        assert_eq!(with(|tab| tab.agent.clone()).as_deref(), Some("b2c3d4e5f60718a9b"));
        assert_eq!(named(&calls).as_deref(), Some("subagent-side:s1:b2c3d4e5f60718a9b"));
        assert!(chat::with(|c| c.session.items.is_empty()));
        // What isn't a subagent of a session changes nothing.
        told(&subagents::show_message("s1", "../x", "x"));
        told(&subagents::show_message("", "a1b2c3d4e5f60718a", "x"));
        assert_eq!(with(|tab| tab.agent.clone()).as_deref(), Some("b2c3d4e5f60718a9b"));
    }

    #[test]
    fn an_artifact_link_in_a_subagents_page_opens_under_the_account_its_chat_said() {
        let calls = record();
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        told(&json!({ "kind": "state", "account": { "name": "work" } }));
        assert!(chat::hook_link("https://claude.ai/artifact/abc"));
        wings_plugin::task::block_on(async {});
        let opened: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "openView").map(|(_, params)| params["args"].clone()).collect();
        // The chat the subagent's page belongs to is the artifact's opener, which "Ask Claude" goes back to.
        assert_eq!(opened, [json!({ "url": "https://claude.ai/artifact/abc", "profile": { "partition": "work", "account": "work" }, "artifact": { "chat": "chat:s1" } })]);
        // Any other https link isn't an artifact: it goes to the plugin that handles it, else the browser, never in an account's profile.
        assert!(chat::hook_link("https://example.com/"));
        wings_plugin::task::block_on(async {});
        assert_eq!(calls.borrow().iter().filter(|(method, _)| method == "openView").count(), 1);
        assert!(calls.borrow().iter().any(|(method, params)| method == "openLink" && params["text"] == "https://example.com/"));
        assert!(!chat::hook_link("mailto:a@example.com"));
    }

    #[test]
    fn a_subagent_tab_reads_up_to_ten_thousand_entries_with_their_strings_cut() {
        let calls = record();
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        wings_plugin::task::block_on(async {});
        let read = calls.borrow().iter().find(|(method, _)| method == "transcript").map(|(_, params)| params.clone()).expect("the transcript is read");
        assert_eq!((read["agent"].as_str(), read["last"].as_u64(), read["cut"].as_u64()), (Some("a1b2c3d4e5f60718a"), Some(10_000), Some(200_000)));
    }

    /// A picture clicked in the sidebar opens over the chat, which has the room: in the sidebar the dialog was its width.
    #[test]
    fn a_picture_clicked_in_the_sidebar_opens_over_the_chat() {
        let calls = record();
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        chat::show_picture("p0123456789abcdef");
        assert!(chat::with(|c| c.picture.is_none()), "not in the sidebar");
        let told_chat = tells(&calls).into_iter().find(|params| params["message"]["kind"] == "picture").expect("the chat is told");
        assert_eq!((told_chat["name"].as_str(), told_chat["message"]["id"].as_str()), (Some("chat:s1"), Some("p0123456789abcdef")));
    }

    #[test]
    fn an_open_running_command_asks_the_chat_for_what_it_prints_and_keeps_its_place_when_it_ends() {
        let calls = record();
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        wings_plugin::task::block_on(async {});
        change(|tab| tab.chat_open = Some(true));
        told(&json!({ "kind": "state", "ready": true, "running": true }));
        let line = |line: Value| told(&json!({ "kind": "line", "line": line }));
        line(json!({ "type": "assistant", "uuid": "u1", "message": { "role": "assistant", "content": [{ "type": "tool_use", "id": "b1", "name": "Bash", "input": { "command": "make test" } }] } }));
        // The page as Wings has it a second on.
        let second = || {
            crate::subagent_view::view();
            host::testing::fire_timers();
            host::testing::settle();
            crate::subagent_view::view().into_iter().map(|node| wings_plugin::ui::tree_json(node).to_string()).collect::<String>()
        };
        let reads = || tells(&calls).iter().filter(|told| told["name"] == "chat:s1" && told["message"] == json!({ "kind": "read", "calls": ["b1"] })).count();
        second();
        second();
        assert_eq!(reads(), 0, "nothing is asked while it is shut");
        chat::with(|c| {
            let first = c.session.items.iter().position(|item| matches!(item, crate::session::Item::Tool(_))).unwrap();
            c.open_steps.insert(c.step_key(first));
            c.open_outputs.insert("b1".into());
        });
        live_output::follow();
        host::testing::settle();
        assert!(second().contains("Waiting for output"));
        assert_eq!(reads(), 1);
        told(&json!({ "kind": "printed", "call": "b1", "text": "case 1.\n", "bytes": 8, "truncated": false }));
        assert!(second().contains("case 1."));
        assert_eq!(reads(), 2);
        // Closed chat: nothing can be asked, and it asks again once it is back.
        told(&json!({ "kind": "state", "ready": false, "running": true }));
        second();
        second();
        assert_eq!(reads(), 2);
        told(&json!({ "kind": "state", "ready": true, "running": true }));
        host::testing::settle();
        assert!(second().contains("case 1."));
        assert_eq!(reads(), 3);
        line(json!({ "type": "user", "uuid": "u2", "message": { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "b1", "content": "case 1.\ncase 2.\nTests  2 passed (2)" }] } }));
        // An answer that comes after its end is left alone.
        told(&json!({ "kind": "printed", "call": "b1", "text": "case 1.\n", "bytes": 8, "truncated": false }));
        let shown = second();
        assert!(shown.contains("case 2.") && live_output::watched("b1"), "{shown}");
        second();
        assert_eq!(reads(), 3, "nothing is asked once it ended");
        assert!(chat::with(|c| c.session.printing.is_empty()));
    }

    #[test]
    fn the_sidebars_pop_out_asks_the_chat_for_a_tab_and_closes_the_sidebar() {
        let calls = record();
        start_sidebar();
        pop_out();
        assert!(tells(&calls).is_empty(), "nothing to pop out while it is empty");
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        pop_out();
        assert_eq!(tells(&calls), [json!({ "name": "chat:s1", "message": subagents::pop_message("a1b2c3d4e5f60718a", "count lines"), "write": false })]);
        // Told first, then closed: a closed page tells nobody.
        let last: Vec<_> = calls.borrow().iter().rev().take(2).map(|(method, params)| (method.clone(), params["id"].clone())).collect();
        assert_eq!(last, [("closeView".to_owned(), json!("subagent")), ("tellPage".to_owned(), Value::Null)]);
    }

    #[test]
    fn a_message_from_the_sidebar_hands_the_chat_exactly_one_write() {
        let calls = record();
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        change(|tab| {
            tab.chat_open = Some(true);
            tab.state = json!({ "kind": "state", "ready": true });
        });
        // Nothing to send from an empty box.
        send();
        assert!(tells(&calls).is_empty());
        chat::with(|c| c.draft = " also count the words ".into());
        send();
        assert_eq!(tells(&calls), [json!({ "name": "chat:s1", "message": subagents::send_message("a1b2c3d4e5f60718a", "count lines", "also count the words"), "write": true })]);
        // The box is empty now, so another Enter sends nothing more.
        send();
        assert_eq!(tells(&calls).len(), 1);
    }

    #[test]
    fn pictures_in_the_box_are_saved_as_files_whose_paths_go_with_the_message() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(if method == "saveImage" { json!("/tmp/wings-images/chat/0a0b.png") } else { Value::Null })
        });
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        change(|tab| {
            tab.chat_open = Some(true);
            tab.state = json!({ "kind": "state", "ready": true });
        });
        chat::add_image("image/png", "AAAA");
        chat::with(|c| c.draft = "see this".into());
        send();
        wings_plugin::task::block_on(async {});
        let paths = ["/tmp/wings-images/chat/0a0b.png".to_owned()];
        assert_eq!(calls.borrow().iter().filter(|(method, _)| method == "saveImage").map(|(_, params)| params.clone()).collect::<Vec<_>>(), [json!({ "data": "AAAA" })]);
        assert_eq!(tells(&calls), [json!({ "name": "chat:s1", "message": subagents::send_message_with_pictures("a1b2c3d4e5f60718a", "count lines", "see this", &paths), "write": true })]);
        assert_eq!(chat::with(|c| c.images.len()), 0);
        // It waits on its way with its picture until the chat passes it on.
        let (said, pictures) = with(|tab| (tab.sent[0].said.clone(), tab.sent[0].pictures.len())).unwrap();
        assert_eq!((said.as_str(), pictures), ("see this", 1));
        assert_eq!(with(|tab| tab.sent[0].told.clone()).unwrap(), subagents::with_pictures("see this", &paths));
    }

    #[test]
    fn a_message_the_subagent_couldnt_be_told_goes_back_in_the_box_with_its_pictures() {
        host::testing::answer(|method, _| Ok(if method == "saveImage" { json!("/tmp/wings-images/chat/0a0b.png") } else { Value::Null }));
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        change(|tab| {
            tab.chat_open = Some(true);
            tab.state = json!({ "kind": "state", "ready": true, "direct": true });
        });
        chat::add_image("image/png", "AAAA");
        chat::with(|c| c.draft = "see this".into());
        send();
        wings_plugin::task::block_on(async {});
        let on_its_way = with(|tab| tab.sent[0].told.clone()).unwrap();
        told(&subagents::not_reached("another message", "gone"));
        assert_eq!(with(|tab| tab.sent.len()), Some(1));
        told(&subagents::not_reached(&on_its_way, "No transcript found"));
        assert_eq!(with(|tab| tab.sent.len()), Some(0));
        assert_eq!(chat::with(|c| (c.draft.clone(), c.images.len())), ("see this".to_owned(), 1));
        assert!(with(|tab| tab.refused.clone()).flatten().unwrap().contains("No transcript found"));
        chat::with(|c| c.images.clear());
    }

    #[test]
    fn a_picture_that_cant_be_saved_stays_in_the_box_and_nothing_is_passed_on() {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if method == "saveImage" { Err("unknown method".to_owned()) } else { Ok(Value::Null) }
        });
        start_sidebar();
        told(&subagents::show_message("s1", "a1b2c3d4e5f60718a", "count lines"));
        change(|tab| {
            tab.chat_open = Some(true);
            tab.state = json!({ "kind": "state", "ready": true });
        });
        chat::add_image("image/png", "AAAA");
        chat::with(|c| c.draft = "see this".into());
        send();
        wings_plugin::task::block_on(async {});
        assert!(tells(&calls).is_empty());
        assert_eq!(chat::with(|c| (c.draft.clone(), c.images.len())), ("see this".to_owned(), 1));
        assert!(with(|tab| tab.refused.clone()).flatten().unwrap().contains("Couldn't save the pictures"));
        chat::with(|c| c.images.clear());
    }
}

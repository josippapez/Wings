//! What the chat hears of claude.ai pages open in the Browser: that an account is signed in there, and that "Ask Claude" was
//! pressed on an artifact it opened, which Wings answers in a chat instead of claude.ai. Sent as the event `claude-ai`.

use crate::{browser_page::with, profile::Profile, tabs::Tab};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap};
use wings_plugin::{host, ui::WebState};

const EVENT: &str = "claude-ai";

/// An artifact the chat opened in a tab: the chat's page, its address and title, and the claude.ai chat last asked for there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artifact {
    pub chat: Option<String>,
    pub url: String,
    pub title: String,
    /// The tab shows the artifact itself. From any other page a claude.ai chat is only that: it would put its own words in the
    /// message box.
    shown: bool,
    asked: Option<String>,
}

impl Artifact {
    pub fn new(chat: Option<String>, url: &str) -> Self {
        Self { chat, url: url.to_owned(), ..Self::default() }
    }
}

/// The path of a claude.ai page, without its query.
fn path(url: &str) -> Option<&str> {
    let rest = url.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    matches!(host, "claude.ai" | "www.claude.ai").then(|| path.split(['?', '#']).next().unwrap_or_default().trim_matches('/'))
}

fn is_artifact(path: &str) -> bool {
    path.starts_with("artifact/") || path.starts_with("code/artifact/")
}

/// Whether `url` is one of claude.ai's chats: any page but its start page, an artifact, and those that sign in or out. The
/// address "Ask Claude" goes to isn't known, so this doesn't look for one.
fn is_chat(url: &str) -> bool {
    path(url).is_some_and(|path| !path.is_empty() && !is_artifact(path) && !matches!(path.split('/').next(), Some("login" | "logout" | "oauth" | "api" | "magic-link")))
}

/// Whether a loaded page says its profile is signed in to claude.ai. A signed-out artifact keeps its address and is titled
/// "Sign in – Claude". None for any other page.
fn signed_in(state: &WebState) -> Option<bool> {
    let path = path(&state.url).filter(|_| !state.loading && state.error.is_none())?;
    if path == "login" || state.title.starts_with("Sign in") {
        return Some(false);
    }
    (!state.title.trim().is_empty()).then_some(true)
}

/// Whether `state` is a claude.ai page in WebKit, which doesn't get past the check claude.ai makes for a real browser.
pub fn stuck_in_webkit(state: &WebState) -> bool {
    state.engine == "webkit" && path(&state.url).is_some()
}

thread_local! {
    /// What was last told of each profile, so a page that goes on loading tells it once.
    static TOLD: RefCell<HashMap<String, bool>> = RefCell::default();
}

/// Tells the chat whether the account of `profile` is signed in to claude.ai, when `state` shows it.
pub fn note_signed_in(profile: Option<&Profile>, state: &WebState) {
    let (Some(profile), Some(on)) = (profile, signed_in(state)) else { return };
    if TOLD.with(|told| told.borrow_mut().insert(profile.partition.clone(), on)) != Some(on) {
        drop(host::emit(EVENT, &json!({ "kind": "signedIn", "partition": profile.partition, "on": on })));
    }
}

fn ask(tab: &Tab, artifact: &Artifact, href: &str) {
    let account = tab.profile.as_ref().map_or(Value::Null, |profile| json!({ "name": profile.account }));
    drop(host::emit(EVENT, &json!({ "kind": "ask", "artifact": artifact.url, "title": artifact.title, "href": href, "account": account, "chat": artifact.chat })));
}

/// The page of the tab `id` went to a claude.ai chat from an artifact the chat opened: it goes back, and Wings' chat hears of it
/// once. True for a state that is only that navigation's.
pub fn went_to_chat(id: &str, state: &WebState) -> bool {
    with(|page| {
        let Some(tab) = page.tabs.get_mut(id) else { return false };
        let Some(artifact) = &mut tab.artifact else { return false };
        if !is_chat(&state.url) {
            artifact.asked = None;
            artifact.shown = path(&state.url).is_some_and(is_artifact);
            if artifact.shown {
                let kept = if state.url == artifact.url { std::mem::take(&mut artifact.title) } else { String::new() };
                artifact.title = if state.title.is_empty() || state.title == "Claude" { kept } else { state.title.clone() };
                artifact.url.clone_from(&state.url);
            }
            return false;
        }
        if !artifact.shown {
            return false;
        }
        if artifact.asked.as_ref() != Some(&state.url) {
            artifact.asked = Some(state.url.clone());
            let artifact = artifact.clone();
            ask(tab, &artifact, &state.url);
            page.tabs.send(id, "back", None);
        }
        true
    })
}

/// `went_to_chat` for a window the page of the tab `id` opens: true when it isn't to open.
pub fn opened_chat(id: &str, url: &str) -> bool {
    with(|page| {
        let Some(tab) = page.tabs.get(id).filter(|_| is_chat(url)) else { return false };
        tab.artifact.as_ref().filter(|artifact| artifact.shown).inspect(|artifact| ask(tab, artifact, url)).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;

    fn at(url: &str, title: &str) -> WebState {
        WebState { url: url.into(), title: title.into(), ..WebState::default() }
    }

    fn told() -> Rc<RefCell<Vec<Value>>> {
        let told = Rc::new(RefCell::new(Vec::new()));
        let kept = told.clone();
        host::testing::answer(move |method, params| {
            if method == "emit" {
                kept.borrow_mut().push(params["data"].clone());
            }
            Ok(Value::Null)
        });
        told
    }

    #[test]
    fn ask_claude_on_an_artifact_goes_back_and_tells_the_chat_once() {
        let told = told();
        let deck = "https://claude.ai/artifact/abc";
        let id = with(|page| {
            let id = page.tabs.open_with(None, Some(deck), Some(Profile::of_account(Some("Work"))));
            page.tabs.get_mut(&id).unwrap().artifact = Some(Artifact::new(Some("chat:s1".into()), deck));
            id
        });
        assert!(!went_to_chat(&id, &at(deck, "Q3 deck")));
        assert!(went_to_chat(&id, &at("https://claude.ai/new?q=why", "Claude")) && went_to_chat(&id, &at("https://claude.ai/new?q=why", "Claude")));
        let asked = json!({ "kind": "ask", "artifact": deck, "title": "Q3 deck", "href": "https://claude.ai/new?q=why", "account": { "name": "Work" }, "chat": "chat:s1" });
        assert_eq!(*told.borrow(), [asked]);
        assert_eq!(with(|page| page.tabs.get(&id).unwrap().commands.last().unwrap()["action"].clone()), "back");
        assert!(opened_chat(&id, "https://claude.ai/chat/9") && !opened_chat(&id, "https://claude.ai/login") && !opened_chat(&id, "https://example.com/new"));
        // From another site the artifact's tab went on to, a claude.ai chat is a page like any other.
        assert!(!went_to_chat(&id, &at("https://example.com/", "Example")));
        assert!(!went_to_chat(&id, &at("https://claude.ai/new?q=planted", "Claude")) && !opened_chat(&id, "https://claude.ai/new?q=planted"));
        assert!(!went_to_chat(&id, &at(deck, "Q3 deck")) && went_to_chat(&id, &at("https://claude.ai/new", "Claude")), "back on the artifact");
        // A tab of the person's own goes to its chats.
        let own = with(|page| page.tabs.open(None, Some("https://claude.ai/")));
        assert!(!went_to_chat(&own, &at("https://claude.ai/new", "Claude")) && !opened_chat(&own, "https://claude.ai/new"));
    }

    #[test]
    fn the_chat_hears_once_that_an_account_is_signed_in() {
        let told = told();
        let work = Profile::of_account(Some("Work"));
        note_signed_in(Some(&work), &WebState { loading: true, ..at("https://claude.ai/", "Claude") });
        note_signed_in(None, &at("https://claude.ai/", "Claude"));
        note_signed_in(Some(&work), &at("https://example.com/", "Claude"));
        assert!(told.borrow().is_empty());
        note_signed_in(Some(&work), &at("https://claude.ai/artifact/a", "Sign in – Claude"));
        note_signed_in(Some(&work), &at("https://claude.ai/", "Claude"));
        note_signed_in(Some(&work), &at("https://claude.ai/recents", "Claude"));
        let on: Vec<Value> = told.borrow().iter().map(|said| said["on"].clone()).collect();
        assert_eq!(on, [json!(false), json!(true)]);
    }
}

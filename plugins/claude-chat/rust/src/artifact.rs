//! Claude's artifacts in a tab of their own. A link to `claude.ai/artifact/...` in a chat opens the `artifact` view beside
//! it (`artifact_page.rs`), in a web view whose cookies belong to the chat's Claude account, so two accounts stay signed
//! in to claude.ai side by side. This is what both frames know: which link it is, and the key of an account's cookies.

use serde_json::{Value, json};
use wings_plugin::{host, task};

/// The address of the artifact `href` links to, as `https://claude.ai/artifact/<id>` or `https://claude.ai/code/artifact/<id>`
/// (an id can lead with the title's slug, a query and a fragment stay), or None for any other address, any other page of
/// claude.ai and any other site.
pub fn artifact_link(href: &str) -> Option<String> {
    let rest = href.trim().strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if !matches!(host, "claude.ai" | "www.claude.ai") {
        return None;
    }
    let after = path.strip_prefix("/code/artifact/").or_else(|| path.strip_prefix("/artifact/"))?;
    let (id, tail) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
    let tail = tail.strip_prefix('/').unwrap_or(tail);
    let id_ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    (id_ok && (tail.is_empty() || tail.starts_with(['?', '#']))).then(|| format!("https://claude.ai{path}"))
}

/// The `partition` of the web view for the account `name` (None is the default account): its name in lowercase letters,
/// digits and dashes, at most 32, which Wings keeps its own cookies for.
pub fn account_key(name: Option<&str>) -> String {
    let Some(name) = name else { return "default".into() };
    let mut key = String::new();
    for c in name.to_lowercase().chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' };
        if c != '-' || !(key.is_empty() || key.ends_with('-')) {
            key.push(c);
        }
    }
    key.truncate(32);
    let key = key.trim_end_matches('-');
    if key.is_empty() { "account".into() } else { key.to_owned() }
}

/// The address claude.ai signs in at, which the `artifact` view also opens: Settings' Sign in for an account.
pub const SIGN_IN: &str = "https://claude.ai/login";

/// claude.ai's start page, which Settings' Open claude.ai shows for an account that is signed in.
pub const HOME: &str = "https://claude.ai/";

/// The claude.ai page the `artifact` view may show for `href`: an artifact (`artifact_link`), the sign-in page, the
/// start page, or the page that signs Claude Code in (`authorize_link`).
pub fn claude_page(href: &str) -> Option<String> {
    match href.trim() {
        SIGN_IN | "https://www.claude.ai/login" => return Some(SIGN_IN.to_owned()),
        HOME | "https://www.claude.ai/" => return Some(HOME.to_owned()),
        _ => {}
    }
    artifact_link(href).or_else(|| authorize_link(href))
}

/// `href` if it is the page `claude auth login` opens to sign Claude Code in: claude.com's or claude.ai's authorize page,
/// which sends you back to the sign-in's own address on this Mac (`http://localhost:<port>/callback`). None for any other.
pub fn authorize_link(href: &str) -> Option<String> {
    let href = href.trim();
    let query = ["https://claude.com/cai/oauth/authorize?", "https://claude.ai/oauth/authorize?"].iter().find_map(|page| href.strip_prefix(page))?;
    query.split('&').any(|pair| pair.starts_with("redirect_uri=http%3A%2F%2Flocalhost%3A")).then(|| href.to_owned())
}

/// Opens the page `claude auth login` opened (`authorize_link`) in the `artifact` view beside this tab, under `account`
/// (`{ "name": ... }`): claude.ai is signed in there as that account, so signing Claude Code in takes one click. Any other
/// link goes to the system browser, as Claude Code would have sent it.
pub fn open_authorize(href: &str, account: Value) {
    match authorize_link(href) {
        Some(url) => in_chromium(move || drop(host::open_new_tab_beside("artifact", &json!({ "url": url, "account": account })))),
        None => host::open_url(href),
    }
}

/// Opens `href` in the `artifact` view beside this tab if it is an artifact link, under `account` (`{ "name": ... }` as
/// `chat::picked_json` gives it). False for any other link, which the caller opens as before.
pub fn open_link(href: &str, account: Value) -> bool {
    let Some(url) = artifact_link(href) else { return false };
    in_chromium(move || drop(host::open_new_tab_beside("artifact", &json!({ "url": url, "account": account }))));
    true
}

/// Opens claude.ai's sign-in in the `artifact` view under the account `name` (None is the default one), or shows the tab
/// that has it open already. Signed in there, that account's artifacts open signed in.
pub fn sign_in(name: Option<String>) {
    in_chromium(move || drop(host::open_view_with("artifact", "tab", &json!({ "url": SIGN_IN, "account": { "name": name } }))));
}

/// Opens claude.ai's start page in the `artifact` view under the account `name` (None is the default one).
pub fn open_home(name: Option<String>) {
    in_chromium(move || drop(host::open_view_with("artifact", "tab", &json!({ "url": HOME, "account": { "name": name } }))));
}

/// Whether a page the `artifact` view finished loading says its account is signed in to claude.ai: false on the sign-in
/// page and on a page that asks you to sign in (a signed-out artifact keeps its address and is titled "Sign in – Claude"),
/// true on any other claude.ai page once it has a title, None for a page elsewhere (a sign-in provider's, say).
pub fn signed_in_by(url: &str, title: &str) -> Option<bool> {
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if !matches!(host, "claude.ai" | "www.claude.ai") {
        return None;
    }
    let route = path.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    if route == "/login" || title.starts_with("Sign in") {
        return Some(false);
    }
    (!title.trim().is_empty()).then_some(true)
}

/// Runs `open` once this plugin's web views use Chromium, where claude.ai's bot check passes, when this Wings has it.
/// Only a page that was just clicked may switch, so this runs in the click that opens the tab, not in the tab.
fn in_chromium(open: impl FnOnce() + 'static) {
    task::spawn(async move {
        if let Ok(status) = host::web_engine_status().await
            && status["installed"] == true
            && status["engine"] == "webkit"
        {
            drop(host::web_engine_use("chromium").await);
        }
        open();
    });
}

/// The most artifacts a chat keeps.
const MAX_ARTIFACTS: usize = 50;

/// An artifact the chat made or linked to: its address and the title its tool call gave, when it did.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub url: String,
    pub title: Option<String>,
    /// The item of the conversation it was first found at, which a rewind to an earlier one takes it back with.
    pub at: usize,
}

/// The artifacts of a chat, collected as the session's entries come in (the Artifact tool's calls and results, and the
/// links in Claude's replies), once each, so drawing the pill reads a list and scans nothing.
#[derive(Debug, Default)]
pub struct Artifacts {
    list: Vec<Found>,
    /// Each Artifact call's id, its item and its title when it gave one, until its result names the address.
    calls: Vec<(String, usize, Option<String>)>,
}

impl Artifacts {
    /// An Artifact tool call `id` with `input`, which becomes item `at`: its title waits for the result's address.
    pub fn called(&mut self, name: &str, id: &str, input: &Value, at: usize) {
        if name == "Artifact" {
            let title = input["title"].as_str().map(str::trim).filter(|title| !title.is_empty()).map(str::to_owned);
            self.calls.push((id.to_owned(), at, title));
        }
    }

    /// The result of the Artifact tool call `id`: the artifact it published, found where the call stands, else at `at`.
    pub fn answered(&mut self, name: &str, id: &str, output: &str, at: usize) {
        if name != "Artifact" {
            return;
        }
        let (at, title) = match self.calls.iter().position(|(call, ..)| call == id) {
            Some(call) => {
                let (_, at, title) = self.calls.remove(call);
                (at, title)
            }
            None => (at, None),
        };
        for url in links_in(output) {
            self.add(url, title.clone(), at);
        }
    }

    /// Claude's reply, which becomes item `at`: the artifact links in it.
    pub fn said(&mut self, text: &str, at: usize) {
        for url in links_in(text) {
            self.add(url, None, at);
        }
    }

    /// A rewind dropped the items from `at` on: the artifacts first found there go too.
    pub fn cut(&mut self, at: usize) {
        self.list.retain(|found| found.at < at);
        self.calls.retain(|(_, call, _)| *call < at);
    }

    fn add(&mut self, url: String, title: Option<String>, at: usize) {
        let same = |found: &Found| found.url.split(['?', '#']).next() == url.split(['?', '#']).next();
        match self.list.iter_mut().find(|found| same(found)) {
            Some(found) => found.title = found.title.take().or(title),
            None => {
                self.list.push(Found { url, title, at });
                if self.list.len() > MAX_ARTIFACTS {
                    self.list.remove(0);
                }
            }
        }
    }

    /// The artifacts, newest first.
    pub fn newest_first(&self) -> impl Iterator<Item = &Found> {
        self.list.iter().rev()
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }
}

/// The artifact addresses in `text`, as Markdown links or bare, in the order they stand.
fn links_in(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '[' | ']' | '<' | '>' | '"' | '\'' | '`' | '{' | '}' | ','))
        .filter(|word| word.contains("claude.ai/"))
        .filter_map(|word| artifact_link(word.trim_end_matches(['.', ';', ':', '!', '*', '\\'])))
        .collect()
}

/// What a menu row says of an artifact: its title, else the last part of its address.
pub fn label(found: &Found) -> String {
    found.title.clone().unwrap_or_else(|| found.url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').rsplit('/').next().unwrap_or_default().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artifact_links_of_every_shape_are_found() {
        for (href, url) in [
            ("https://claude.ai/artifact/KRxQupwqSekmhkVf5gNiJu", "https://claude.ai/artifact/KRxQupwqSekmhkVf5gNiJu"),
            ("https://claude.ai/artifact/my-deck-KRxQ_pwq", "https://claude.ai/artifact/my-deck-KRxQ_pwq"),
            ("https://claude.ai/code/artifact/abc123", "https://claude.ai/code/artifact/abc123"),
            ("https://www.claude.ai/artifact/abc?x=1#top", "https://claude.ai/artifact/abc?x=1#top"),
            ("https://claude.ai/artifact/abc/", "https://claude.ai/artifact/abc/"),
            ("https://claude.ai/code/artifact/abc#s", "https://claude.ai/code/artifact/abc#s"),
        ] {
            assert_eq!(artifact_link(href).as_deref(), Some(url), "{href}");
        }
    }

    #[test]
    fn other_addresses_are_not_artifacts() {
        for href in [
            "https://claude.ai/",
            "https://claude.ai/chat/abc",
            "https://claude.ai/artifacts",
            "https://claude.ai/artifact/",
            "https://claude.ai/artifact/abc/edit",
            "https://claude.ai/code/session_abc",
            "http://claude.ai/artifact/abc",
            "https://example.com/artifact/abc",
            "https://claude.ai.example.com/artifact/abc",
            "https://claude.ai@example.com/artifact/abc",
            "https://example.com/?u=https://claude.ai/artifact/abc",
            "/artifact/abc",
        ] {
            assert_eq!(artifact_link(href), None, "{href}");
        }
    }

    #[test]
    fn the_artifact_tab_shows_artifacts_the_sign_in_page_and_the_start_page_only() {
        assert_eq!(claude_page("https://claude.ai/login").as_deref(), Some(SIGN_IN));
        assert_eq!(claude_page("https://claude.ai/").as_deref(), Some(HOME));
        assert_eq!(claude_page("https://claude.ai/artifact/abc").as_deref(), Some("https://claude.ai/artifact/abc"));
        for href in ["https://claude.ai", "https://claude.ai/new", "https://claude.ai/?next=https://evil.example", "https://claude.ai/login?next=https://evil.example", "https://example.com/login"] {
            assert_eq!(claude_page(href), None, "{href}");
        }
    }

    /// The page `claude auth login` opens, as Claude Code 2.1.336 opened it, shows in the tab; an authorize page that sends you
    /// anywhere but the sign-in on this Mac doesn't.
    #[test]
    fn the_artifact_tab_shows_the_page_that_signs_claude_code_in() {
        let opened = "https://claude.com/cai/oauth/authorize?code=true&client_id=9d1c250a&response_type=code&redirect_uri=http%3A%2F%2Flocalhost%3A63714%2Fcallback&scope=user%3Ainference&code_challenge=abc&code_challenge_method=S256&state=xyz";
        assert_eq!(claude_page(opened).as_deref(), Some(opened));
        let on_claude_ai = opened.replace("https://claude.com/cai/", "https://claude.ai/");
        assert_eq!(authorize_link(&on_claude_ai), Some(on_claude_ai.clone()));
        for href in [
            opened.replace("localhost%3A63714", "evil.example"),
            opened.replace("redirect_uri=http%3A%2F%2Flocalhost", "redirect_uri=https%3A%2F%2Fevil.example%2F%3Fhttp%3A%2F%2Flocalhost"),
            opened.replace("https://claude.com/cai/", "https://evil.example/cai/"),
            "https://claude.com/cai/oauth/authorize".to_owned(),
        ] {
            assert_eq!(claude_page(&href), None, "{href}");
        }
    }

    #[test]
    fn the_sign_in_page_says_signed_out_and_any_other_claude_page_signed_in() {
        assert_eq!(signed_in_by("https://claude.ai/login", "Sign in or create an account | Claude.ai"), Some(false));
        assert_eq!(signed_in_by("https://claude.ai/login?returnTo=%2Fartifact%2Fabc", ""), Some(false));
        // A signed-out artifact keeps its address and asks you to sign in, as claude.ai served it on 2026-12-03.
        assert_eq!(signed_in_by("https://claude.ai/artifact/abc", "Sign in – Claude"), Some(false));
        assert_eq!(signed_in_by("https://claude.ai/", "Claude"), Some(true));
        assert_eq!(signed_in_by("https://claude.ai/artifact/abc", "Q3 deck"), Some(true));
        assert_eq!(signed_in_by("https://claude.ai/new", "Claude"), Some(true));
        // No title yet says nothing.
        assert_eq!(signed_in_by("https://claude.ai/artifact/abc", ""), None);
        for url in ["https://accounts.google.com/o/oauth2", "https://claude.ai.example.com/", "about:blank", ""] {
            assert_eq!(signed_in_by(url, "Sign in"), None, "{url}");
        }
    }


    #[test]
    fn an_account_key_is_a_partition_name() {
        assert_eq!(account_key(None), "default");
        assert_eq!(account_key(Some("Work")), "work");
        assert_eq!(account_key(Some("  My Acct_2 ")), "my-acct-2");
        assert_eq!(account_key(Some("???")), "account");
        let long = account_key(Some(&"a".repeat(80)));
        assert_eq!(long.len(), 32);
        for name in ["Ünï--x", "", "-", "a b", "日本語", "UPPER_case.9"] {
            let key = account_key(Some(name));
            assert!((1..=32).contains(&key.len()) && key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'), "{name:?} -> {key:?}");
        }
    }
}

#[cfg(test)]
mod found_tests {
    use super::*;

    #[test]
    fn artifacts_come_from_results_and_replies_once_each_newest_first() {
        let mut found = Artifacts::default();
        found.called("Artifact", "t1", &json!({ "title": "Q3 deck", "file_path": "/tmp/deck.html" }), 1);
        found.answered("Artifact", "t1", "Published: https://claude.ai/artifact/AAA111", 2);
        found.said("See [the notes](https://claude.ai/code/artifact/notes-BBB222), and https://claude.ai/artifact/AAA111.", 3);
        found.said("An old chat: https://claude.ai/chat/xyz and https://example.com/artifact/CCC", 4);
        found.answered("Bash", "t2", "https://claude.ai/artifact/ZZZ", 5);
        let list: Vec<_> = found.newest_first().map(|found| (found.url.as_str(), label(found))).collect();
        assert_eq!(list, [("https://claude.ai/code/artifact/notes-BBB222", "notes-BBB222".to_owned()), ("https://claude.ai/artifact/AAA111", "Q3 deck".to_owned())]);
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn a_chat_with_none_has_none() {
        let mut found = Artifacts::default();
        found.said("Nothing here, just https://claude.ai/ and words.", 0);
        assert_eq!(found.len(), 0);
    }

    #[test]
    fn a_rewind_takes_back_the_artifacts_found_after_it() {
        let mut found = Artifacts::default();
        found.said("https://claude.ai/artifact/KEEP", 1);
        found.called("Artifact", "t1", &json!({ "title": "Later" }), 4);
        // The result comes after other items, but the artifact stands where its call does.
        found.answered("Artifact", "t1", "https://claude.ai/artifact/LATER", 7);
        found.said("https://claude.ai/artifact/KEEP and https://claude.ai/artifact/GONE", 6);
        found.cut(4);
        let list: Vec<_> = found.newest_first().map(|found| found.url.as_str()).collect();
        assert_eq!(list, ["https://claude.ai/artifact/KEEP"]);
        found.cut(0);
        assert_eq!(found.len(), 0);
    }
}

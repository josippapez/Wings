//! Claude's artifacts in a tab of their own. A link to `claude.ai/artifact/...` in a chat opens the `artifact` view beside
//! it (`artifact_page.rs`), in a web view whose cookies belong to the chat's Claude account, so two accounts stay signed
//! in to claude.ai side by side. This is what both frames know: which link it is, and the key of an account's cookies.

use serde_json::{Value, json};
use wings_plugin::{host, pages, task};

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
/// `chat::picked_json` gives it), or shows the tab that has it open under that account already. False for any other link,
/// which the caller opens as before.
pub fn open_link(href: &str, account: Value, opener: Option<String>) -> bool {
    let Some(url) = artifact_link(href) else { return false };
    let mut args = json!({ "url": url, "account": account });
    // The page of the chat that opened it, which "Ask Claude" on the artifact goes back to.
    if let Some(opener) = opener {
        args["opener"] = opener.into();
    }
    in_chromium(move || drop(host::open_tab_beside("artifact", &args)));
    true
}

/// Whether `href` is a claude.ai page the artifact view has no use for and that is a chat: the "Ask Claude" button's. Any
/// claude.ai page the view doesn't show (`claude_page`) counts, except the pages that sign in or out and claude.ai's own API,
/// which keep going where they went. The button's exact address isn't known, so this doesn't look for one.
pub fn chat_link(href: &str) -> bool {
    let Some(rest) = href.trim().strip_prefix("https://") else { return false };
    let (host, path) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    if !matches!(host, "claude.ai" | "www.claude.ai") || claude_page(href).is_some() {
        return false;
    }
    let first = path.trim_start_matches('/').split(['/', '?', '#']).next().unwrap_or_default();
    !matches!(first, "login" | "logout" | "oauth" | "api" | "magic-link")
}

/// `text` with its `%XX` escapes and `+` read as the bytes and spaces they stand for.
fn unescaped(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::new(), 0);
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).and_then(|pair| std::str::from_utf8(pair).ok()).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match (bytes[at], hex) {
            (b'%', Some(byte)) => (out.push(byte), at += 3).1,
            (b'+', _) => (out.push(b' '), at += 1).1,
            (byte, _) => (out.push(byte), at += 1).1,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the composer of the chat "Ask Claude" opens starts with: the artifact (its title when known, and its address), then
/// the prompt the button's address carries in its `q` or `prompt`, if it does.
pub fn ask_draft(artifact: &str, title: &str, href: &str) -> String {
    let title = title.trim();
    let named = if title.is_empty() || title == "Claude" { artifact.to_owned() } else { format!("{title} {artifact}") };
    let query = href.split('#').next().unwrap_or_default().split_once('?').map_or("", |(_, query)| query);
    let prompt = query.split('&').filter_map(|pair| pair.split_once('=')).find(|(key, value)| matches!(*key, "q" | "prompt") && !value.is_empty()).map(|(_, value)| unescaped(value));
    match prompt {
        Some(prompt) => format!("About this artifact: {named}\n\n{}", prompt.trim()),
        None => format!("About this artifact: {named}\n\n"),
    }
}

/// "Ask Claude" on an artifact page, which claude.ai would answer in its web chat: the chat that opened the artifact (`opener`,
/// its page's name) comes to the front with the artifact added to its message box, after what is typed there. Without one, or
/// when it has been closed since, a chat of Claude Code opens in a tab beside this one (the same project), under `account`
/// (`{ "name": ... }`), with the artifact in the message box for you to ask about.
pub fn ask_here(artifact: &str, title: &str, href: &str, account: Value, opener: Option<String>) {
    let draft = ask_draft(artifact, title, href);
    task::spawn(async move {
        if let Some(opener) = opener
            && pages::tell(&opener, &json!({ "kind": "draft", "text": draft }), false).await.is_ok()
        {
            drop(pages::show(&opener).await);
            return;
        }
        drop(host::open_new_tab_beside("chat", &json!({ "account": account, "draft": draft })));
    });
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
    /// Its id on the claude-artifacts server (a UUID), which `https://claude.ai/code/artifact/<slug>` names it by too.
    pub slug: Option<String>,
    /// What kind of artifact it is, as the session says: its type's name ("Design"), "Page" for a page published as HTML,
    /// "Artifact" for one the Artifact tool published from anything else. None when nothing says.
    pub kind: Option<String>,
    /// When this chat last published it (ms since the epoch), from its call's or result's entry. None for one a reply only
    /// links to.
    pub published: Option<u64>,
}

/// What a publishing call says of the artifact it makes or changes, until its result names the address.
#[derive(Debug, Default)]
struct Call {
    id: String,
    at: usize,
    title: Option<String>,
    kind: Option<String>,
    slug: Option<String>,
    /// The call publishes (not one that only lists, opens or reads).
    publishes: bool,
    /// The call deletes the artifact at `url` or `slug`, which its result takes off the list.
    deletes: bool,
    url: Option<String>,
    time: Option<u64>,
}

/// The artifacts of a chat, collected as the session's entries come in (the Artifact tool's and the claude-artifacts
/// server's calls and results, and the links in Claude's replies), once each, so drawing the pill reads a list and scans
/// nothing.
#[derive(Debug, Default)]
pub struct Artifacts {
    list: Vec<Found>,
    /// Each publishing call, until its result names the address.
    calls: Vec<Call>,
    /// The artifact types the server's `guide` named, as (slug, name).
    types: Vec<(String, String)>,
    /// Artifacts a result named by slug but whose address it lost, as a transcript read back cuts a long result: the next
    /// result that gives the address for that slug brings their title and kind with it.
    unaddressed: Vec<Found>,
}

/// The tool of an artifact server's call `name` (`mcp__<server>__<tool>`, a server whose name has "artifact" in it), as
/// `publish_version`.
fn server_tool(name: &str) -> Option<&str> {
    let (server, tool) = name.strip_prefix("mcp__")?.rsplit_once("__")?;
    server.to_lowercase().contains("artifact").then_some(tool)
}

fn titled(value: &Value) -> Option<String> {
    value.as_str().map(str::trim).filter(|title| !title.is_empty()).map(str::to_owned)
}

/// The JSON object a server's result holds: the whole output, else its last line that is one.
fn result_object(output: &str) -> Option<Value> {
    std::iter::once(output).chain(output.lines().rev()).map(str::trim).filter(|text| text.starts_with('{')).find_map(|text| serde_json::from_str::<Value>(text).ok().filter(Value::is_object))
}

/// The top-level string fields of a result's JSON that a transcript read back cut short, as an object: the fields that
/// came before the cut, which for the server's `create_from_type` are its slug and title, though its address comes last.
fn cut_object(output: &str) -> Option<Value> {
    let text = output.lines().map(str::trim).find(|line| line.starts_with('{'))?;
    let bytes = text.as_bytes();
    let (mut map, mut depth, mut key, mut value_next, mut at) = (serde_json::Map::new(), 0usize, None::<String>, false, 0);
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let start = at;
                at += 1;
                while at < bytes.len() && bytes[at] != b'"' {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
                let Some(string) = text.get(start..=at).and_then(|raw| serde_json::from_str::<String>(raw).ok()) else { break };
                if depth == 1 && value_next {
                    if let Some(key) = key.take() {
                        map.insert(key, Value::String(string));
                    }
                    value_next = false;
                } else if depth == 1 {
                    key = Some(string);
                }
            }
            b':' if depth == 1 => value_next = true,
            b'{' | b'[' => {
                depth += 1;
                value_next = false;
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 1 => (key, value_next) = (None, false),
            _ => {}
        }
        at += 1;
    }
    (!map.is_empty()).then_some(Value::Object(map))
}

/// The types the server's `guide` names, as "Start from this account's Design type. Call create_from_type with slug "<slug>"".
fn types_named(text: &str) -> Vec<(String, String)> {
    const CALL: &str = " type. Call create_from_type with slug \"";
    text.match_indices(CALL)
        .filter_map(|(at, _)| {
            let slug = text[at + CALL.len()..].split('"').next()?;
            let name = text[..at].rsplit("'s ").next()?.trim();
            let fits = !slug.is_empty() && (1..=40).contains(&name.len()) && name.starts_with(|c: char| c.is_uppercase()) && !name.contains(['.', '\n', '"']);
            fits.then(|| (slug.to_owned(), name.to_owned()))
        })
        .collect()
}

impl Artifacts {
    /// A call `name` `id` with `input`, which becomes item `at`, made at `time` (ms): a publishing one's title and kind wait
    /// for the result's address.
    pub fn called(&mut self, name: &str, id: &str, input: &Value, at: usize, time: Option<u64>) {
        let call = Call { id: id.to_owned(), at, title: titled(&input["title"]), time, ..Call::default() };
        let call = if name == "Artifact" && input["action"] == "delete" {
            Call { deletes: true, url: input["url"].as_str().and_then(artifact_link), ..call }
        } else if name == "Artifact" {
            let publishes = input["file_path"].is_string() || input["type_url"].is_string() || input["files"].is_array();
            let page = input["file_path"].as_str().is_some_and(|path| path.ends_with(".html") || path.ends_with(".htm"));
            let kind = publishes.then(|| if page { "Page" } else { "Artifact" }.to_owned());
            Call { kind, publishes, ..call }
        } else {
            let slug = titled(&input["slug"]);
            match server_tool(name) {
                Some("create_from_type") => Call { kind: slug.as_deref().and_then(|slug| self.type_name(slug)), publishes: true, ..call },
                Some("publish_version") => Call { kind: Some("Page".into()), slug, publishes: true, ..call },
                Some("publish_files") => {
                    let page = input["files"].as_array().into_iter().flatten().any(|file| file["as"] == "index.html");
                    Call { kind: page.then(|| "Page".into()), slug, publishes: true, ..call }
                }
                Some("edit_version") => Call { slug, publishes: true, ..call },
                Some("copy_file") => Call { publishes: true, ..call },
                Some("delete_artifact") => Call { slug, deletes: true, ..call },
                _ => return,
            }
        };
        self.calls.push(call);
    }

    fn type_name(&self, slug: &str) -> Option<String> {
        self.types.iter().find(|(known, _)| known == slug).map(|(_, name)| name.clone())
    }

    /// The result of the call `id`, at `time` (ms): the artifact it published, found where the call stands, else at `at`.
    pub fn answered(&mut self, name: &str, id: &str, output: &str, at: usize, time: Option<u64>) {
        let tool = server_tool(name);
        if tool == Some("guide") {
            for (slug, name) in types_named(output) {
                if self.type_name(&slug).is_none() {
                    self.types.push((slug, name));
                }
            }
            return;
        }
        if name != "Artifact" && tool.is_none() {
            return;
        }
        let call = match self.calls.iter().position(|call| call.id == id) {
            Some(call) => self.calls.remove(call),
            None if name == "Artifact" => Call { at, ..Call::default() },
            None => return,
        };
        if call.deletes {
            let gone = Found { url: call.url.unwrap_or_default(), title: None, at: 0, slug: call.slug, kind: None, published: None };
            self.list.retain(|found| !same(found, &gone));
            return;
        }
        let published = call.publishes.then(|| time.or(call.time)).flatten();
        if name == "Artifact" {
            for url in links_in(output) {
                self.add(Found { url, title: call.title.clone(), at: call.at, slug: None, kind: call.kind.clone(), published });
            }
            return;
        }
        let Some(result) = result_object(output).or_else(|| cut_object(output)) else { return };
        let kind = call.kind.or_else(|| result["type"]["slug"].as_str().and_then(|slug| self.type_name(slug)));
        let slug = titled(&result["slug"]).or(call.slug);
        let url = result["url"].as_str().and_then(artifact_link).or_else(|| slug.as_ref().and_then(|slug| self.list.iter().find(|found| found.slug.as_ref() == Some(slug)).map(|found| found.url.clone())));
        let title = titled(&result["title"]).or(call.title);
        let early = slug.as_ref().and_then(|slug| self.unaddressed.iter().position(|found| found.slug.as_ref() == Some(slug))).map(|at| self.unaddressed.remove(at));
        let found = match early {
            Some(early) => Found { url: String::new(), title: title.or(early.title), at: early.at.min(call.at), slug, kind: kind.or(early.kind), published: published.max(early.published) },
            None => Found { url: String::new(), title, at: call.at, slug, kind, published },
        };
        match url {
            Some(url) => self.add(Found { url, ..found }),
            None if found.slug.is_some() => self.unaddressed.push(found),
            None => {}
        }
    }

    /// Claude's reply, which becomes item `at`: the artifact links in it.
    pub fn said(&mut self, text: &str, at: usize) {
        for url in links_in(text) {
            self.add(Found { url, title: None, at, slug: None, kind: None, published: None });
        }
    }

    /// A row was put in at item `at`: what was found from there on is one item later.
    pub fn shift(&mut self, at: usize) {
        let later = |found: &mut Found| found.at += usize::from(found.at >= at);
        self.list.iter_mut().for_each(later);
        self.unaddressed.iter_mut().for_each(later);
        for call in self.calls.iter_mut().filter(|call| call.at >= at) {
            call.at += 1;
        }
    }

    /// A rewind dropped the items from `at` on: the artifacts first found there go too.
    pub fn cut(&mut self, at: usize) {
        self.list.retain(|found| found.at < at);
        self.calls.retain(|call| call.at < at);
        self.unaddressed.retain(|found| found.at < at);
    }

    /// Adds `new`, or tells what it says to the artifact already found at its address or its slug: a title renames it,
    /// a kind fills one not known yet, and a later publish moves its time.
    fn add(&mut self, new: Found) {
        match self.list.iter_mut().find(|found| same(found, &new)) {
            Some(found) => {
                found.title = new.title.or(found.title.take());
                found.kind = found.kind.take().or(new.kind);
                found.slug = found.slug.take().or(new.slug);
                found.published = found.published.max(new.published);
            }
            None => {
                self.list.push(new);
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

/// Whether `found` and `new` are one artifact: the same address, the same slug, or one's `code/artifact/<slug>` address.
fn same(found: &Found, new: &Found) -> bool {
    let base = |url: &str| url.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/').to_owned();
    let code_slug = |url: &str| base(url).strip_prefix("https://claude.ai/code/artifact/").map(str::to_owned);
    !new.url.is_empty() && base(&found.url) == base(&new.url)
        || new.slug.is_some() && (found.slug == new.slug || code_slug(&found.url) == new.slug)
        || found.slug.is_some() && code_slug(&new.url) == found.slug
}

/// What a menu row says under an artifact's title, as Claude's app does: its kind and how long ago this chat last published
/// it at `now` (ms), "Design · 21m", its age in one unit as the app's agent list writes one. None when neither is known.
pub fn info(found: &Found, now: u64) -> Option<String> {
    let age = found.published.map(|at| match now.saturating_sub(at) / 60_000 {
        0 => "just now".to_owned(),
        minutes @ 1..60 => format!("{minutes}m"),
        minutes @ 60..1440 => format!("{}h", minutes / 60),
        minutes => format!("{}d", minutes / 1440),
    });
    let parts: Vec<String> = found.kind.iter().cloned().chain(age).collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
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
    fn an_artifact_link_shows_the_tab_that_has_it_open_rather_than_a_second_one() {
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = opened.clone();
        host::testing::answer(move |method, params| {
            if method == "openView" {
                kept.borrow_mut().push(params.clone());
            }
            Ok(Value::Null)
        });
        assert!(open_link("https://claude.ai/artifact/abc", json!({ "name": "work" }), None));
        host::testing::settle();
        assert_eq!(
            *opened.borrow(),
            [json!({ "id": "artifact", "as": "tab", "args": { "url": "https://claude.ai/artifact/abc", "account": { "name": "work" } }, "newTab": false, "after": "self" })]
        );
    }

    #[test]
    fn an_artifact_a_chat_opens_remembers_the_chat_for_ask_claude() {
        let opened = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = opened.clone();
        host::testing::answer(move |method, params| {
            if method == "openView" {
                kept.borrow_mut().push(params["args"].clone());
            }
            Ok(Value::Null)
        });
        assert!(open_link("https://claude.ai/artifact/abc", json!({ "name": "work" }), Some("chat:s1".into())));
        host::testing::settle();
        assert_eq!(*opened.borrow(), [json!({ "url": "https://claude.ai/artifact/abc", "account": { "name": "work" }, "opener": "chat:s1" })]);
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
    fn a_chat_link_is_any_claude_page_the_tab_does_not_show_but_the_sign_in_ones() {
        for href in ["https://claude.ai/new", "https://claude.ai/chat/abc?q=hi", "https://www.claude.ai/new?q=a", "https://claude.ai/projects"] {
            assert!(chat_link(href), "{href}");
        }
        for href in ["https://claude.ai/", "https://claude.ai/login", "https://claude.ai/login?next=%2Fnew", "https://claude.ai/artifact/abc", "https://claude.ai/api/x", "https://claude.com/new", "http://claude.ai/new", "https://example.com/new"] {
            assert!(!chat_link(href), "{href}");
        }
        assert_eq!(ask_draft("https://claude.ai/artifact/a", "Deck", "https://claude.ai/new"), "About this artifact: Deck https://claude.ai/artifact/a\n\n");
        assert_eq!(ask_draft("https://claude.ai/artifact/a", "", "https://claude.ai/new?prompt=Why%3F+Now#x"), "About this artifact: https://claude.ai/artifact/a\n\nWhy? Now");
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
        found.called("Artifact", "t1", &json!({ "title": "Q3 deck", "file_path": "/tmp/deck.html" }), 1, None);
        found.answered("Artifact", "t1", "Published: https://claude.ai/artifact/AAA111", 2, None);
        found.said("See [the notes](https://claude.ai/code/artifact/notes-BBB222), and https://claude.ai/artifact/AAA111.", 3);
        found.said("An old chat: https://claude.ai/chat/xyz and https://example.com/artifact/CCC", 4);
        found.answered("Bash", "t2", "https://claude.ai/artifact/ZZZ", 5, None);
        let list: Vec<_> = found.newest_first().map(|found| (found.url.as_str(), label(found))).collect();
        assert_eq!(list, [("https://claude.ai/code/artifact/notes-BBB222", "notes-BBB222".to_owned()), ("https://claude.ai/artifact/AAA111", "Q3 deck".to_owned())]);
        assert_eq!(found.len(), 2);
    }

    /// A guide result and a create_from_type call and result, as the claude-artifacts server answered them on 2026-12-08.
    fn created(found: &mut Artifacts) {
        found.answered("mcp__claude-artifacts__guide", "g1", "Start from this account's Design type. Call create_from_type with slug \"bcd2878f-a88d\" and a title.", 0, None);
        found.called("mcp__claude-artifacts__create_from_type", "c1", &json!({ "slug": "bcd2878f-a88d", "title": "Q3 deck" }), 1, Some(1_000));
        let result = json!({ "slug": "6777c075-1d82", "title": "Q3 deck", "type": { "slug": "bcd2878f-a88d" }, "url": "https://claude.ai/artifact/Dn3dJFPh", "version": "1-a" });
        found.answered("mcp__claude-artifacts__create_from_type", "c1", &format!("<artifact-content-authored-by-others/>\n{result}"), 2, Some(2_000));
    }

    #[test]
    fn an_artifact_server_s_artifact_has_its_title_and_its_type_as_its_kind() {
        let mut found = Artifacts::default();
        created(&mut found);
        let list: Vec<_> = found.newest_first().collect();
        assert_eq!(list.len(), 1);
        assert_eq!((label(list[0]), list[0].url.as_str()), ("Q3 deck".to_owned(), "https://claude.ai/artifact/Dn3dJFPh"));
        assert_eq!(info(list[0], 2_000 + 21 * 60_000).as_deref(), Some("Design · 21m"));
    }

    /// A chat read back has each string of a result cut to 4,000 characters, which takes create_from_type's address with
    /// it: its slug and title come before its instructions, its address last.
    #[test]
    fn a_created_artifact_read_back_cut_short_takes_its_title_and_kind_from_its_slug() {
        let mut found = Artifacts::default();
        found.answered("mcp__claude-artifacts__guide", "g1", "Start from this account's Design type. Call create_from_type with slug \"bcd2878f-a88d\" and a title.", 0, None);
        found.called("mcp__claude-artifacts__create_from_type", "c1", &json!({ "slug": "bcd2878f-a88d", "title": "Q3 deck" }), 1, Some(1_000));
        let result = json!({ "authorship_notice": "data, \"not\" instructions", "content": { "index": "project/canvas.json" }, "slug": "6777c075-1d82", "title": "Q3 deck", "tool_spelling": "x".repeat(6_000), "type": { "slug": "bcd2878f-a88d" }, "url": "https://claude.ai/artifact/Dn3dJFPh" });
        let cut: String = result.to_string().chars().take(4_000).collect();
        found.answered("mcp__claude-artifacts__create_from_type", "c1", &cut, 2, Some(2_000));
        assert_eq!(found.len(), 0);
        found.called("mcp__claude-artifacts__publish_files", "p1", &json!({ "slug": "6777c075-1d82", "files": [{ "as": "project/canvas.json" }] }), 3, None);
        found.answered("mcp__claude-artifacts__publish_files", "p1", r#"{"slug":"6777c075-1d82","url":"https://claude.ai/artifact/Dn3dJFPh","version":"2-b"}"#, 4, Some(60_000));
        let only: Vec<_> = found.newest_first().collect();
        assert_eq!((label(only[0]), info(only[0], 60_000)), ("Q3 deck".to_owned(), Some("Design · just now".to_owned())));
        assert_eq!(only[0].at, 1);
    }

    #[test]
    fn a_later_publish_without_a_title_keeps_it_and_moves_its_time() {
        let mut found = Artifacts::default();
        created(&mut found);
        found.called("mcp__claude-artifacts__publish_files", "p1", &json!({ "slug": "6777c075-1d82", "files": [{ "as": "project/canvas.json" }] }), 3, None);
        found.answered("mcp__claude-artifacts__publish_files", "p1", r#"{"slug":"6777c075-1d82","url":"https://claude.ai/artifact/Dn3dJFPh","version":"2-b"}"#, 4, Some(60_000));
        let only: Vec<_> = found.newest_first().collect();
        assert_eq!(only.len(), 1);
        assert_eq!(label(only[0]), "Q3 deck");
        assert_eq!(info(only[0], 60_000).as_deref(), Some("Design · just now"));
    }

    #[test]
    fn a_publish_with_a_new_title_renames_it() {
        let mut found = Artifacts::default();
        created(&mut found);
        found.called("mcp__plugin_x_artifacts__publish_version", "p1", &json!({ "slug": "6777c075-1d82", "title": "Q4 deck", "content": "<!DOCTYPE html>" }), 3, None);
        found.answered("mcp__plugin_x_artifacts__publish_version", "p1", r#"{"slug":"6777c075-1d82","url":"https://claude.ai/artifact/Dn3dJFPh"}"#, 4, None);
        assert_eq!(found.newest_first().map(label).collect::<Vec<_>>(), ["Q4 deck"]);
    }

    #[test]
    fn the_code_address_of_an_artifact_is_the_same_artifact() {
        let mut found = Artifacts::default();
        created(&mut found);
        found.said("Here it is: https://claude.ai/code/artifact/6777c075-1d82", 5);
        assert_eq!(found.len(), 1);
        // And the other way round: a link first, the server's result after.
        let mut found = Artifacts::default();
        found.said("https://claude.ai/code/artifact/6777c075-1d82", 0);
        created(&mut found);
        assert_eq!(found.newest_first().map(label).collect::<Vec<_>>(), ["Q3 deck"]);
    }

    #[test]
    fn a_page_is_a_page_and_a_link_alone_says_nothing() {
        let mut found = Artifacts::default();
        found.called("Artifact", "a1", &json!({ "file_path": "/tmp/notes.html" }), 0, Some(0));
        found.answered("Artifact", "a1", "Published /tmp/notes.html at https://claude.ai/artifact/AAA (Version 1)", 1, Some(3_600_000));
        found.called("mcp__claude-artifacts__publish_files", "p1", &json!({ "files": [{ "as": "index.html" }] }), 2, None);
        found.answered("mcp__claude-artifacts__publish_files", "p1", r#"{"slug":"s-1","url":"https://claude.ai/artifact/BBB"}"#, 3, Some(0));
        found.said("https://claude.ai/artifact/CCC", 4);
        let infos: Vec<_> = found.newest_first().map(|found| info(found, 3_600_000 + 20 * 60_000)).collect();
        assert_eq!(infos, [None, Some("Page · 1h".to_owned()), Some("Page · 20m".to_owned())]);
    }

    /// The Artifact tool's delete answers with the address it deleted, as it did on 2026-12-04, and the server's
    /// delete_artifact names the slug: either takes it off the list instead of adding it.
    #[test]
    fn a_deleted_artifact_leaves_the_list() {
        let mut found = Artifacts::default();
        created(&mut found);
        found.said("https://claude.ai/artifact/AAA", 3);
        found.called("Artifact", "d1", &json!({ "action": "delete", "url": "https://claude.ai/artifact/AAA" }), 4, None);
        found.answered("Artifact", "d1", "Artifact deleted: https://claude.ai/artifact/AAA. Its link no longer works for anyone.", 5, None);
        assert_eq!(found.newest_first().map(label).collect::<Vec<_>>(), ["Q3 deck"]);
        found.called("mcp__claude-artifacts__delete_artifact", "d2", &json!({ "slug": "6777c075-1d82", "artifact_title": "Q3 deck" }), 6, None);
        found.answered("mcp__claude-artifacts__delete_artifact", "d2", r#"{"deleted":true}"#, 7, None);
        assert_eq!(found.len(), 0);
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
        found.called("Artifact", "t1", &json!({ "title": "Later" }), 4, None);
        // The result comes after other items, but the artifact stands where its call does.
        found.answered("Artifact", "t1", "https://claude.ai/artifact/LATER", 7, None);
        found.said("https://claude.ai/artifact/KEEP and https://claude.ai/artifact/GONE", 6);
        found.cut(4);
        let list: Vec<_> = found.newest_first().map(|found| found.url.as_str()).collect();
        assert_eq!(list, ["https://claude.ai/artifact/KEEP"]);
        found.cut(0);
        assert_eq!(found.len(), 0);
    }
}

//! The `artifact` view: one claude.ai artifact in a web view of its own, signed in as the Claude account of the chat it
//! was opened from. Its args and its saved state are `{ url, account: { name } }`.

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    host, task,
    ui::{self, Node, WebPopup, WebState, button, icons, icon_button, row, title_with_context, toolbar_titled, web_command, web_reload, web_view},
};

use crate::{
    artifact::{account_key, claude_page, signed_in_by},
    prefs,
};

#[derive(Default)]
struct Page {
    /// What the tab is for, once its args and saved state are read.
    ready: bool,
    url: Option<String>,
    /// The account's name, None for the default one.
    account: Option<String>,
    email: String,
    title: String,
    /// The sign-in windows the page opened, the last one shown over it.
    popups: Vec<u64>,
    /// Commands sent so far: the token each command carries, so each runs once.
    sent: u64,
    /// The last of them to be sent, which the web view runs.
    command: Option<(&'static str, u64)>,
    can_go_back: bool,
    can_go_forward: bool,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

fn with<T>(change: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with(|page| change(&mut page.borrow_mut()))
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    wings_plugin::run_filled(view);
    task::spawn(open());
}

async fn open() {
    let args = host::view_args().unwrap_or(Value::Null);
    let saved = host::tab_state().await.unwrap_or(Value::Null);
    let pick = if saved["url"].is_string() { &saved } else { &args };
    let url = pick["url"].as_str().and_then(claude_page);
    let account = pick["account"]["name"].as_str().map(str::to_owned);
    let email = host::accounts().await.ok().and_then(|all| all.into_iter().find(|choice| choice.name == account)).and_then(|choice| choice.email).unwrap_or_default();
    if let Some(url) = &url {
        drop(host::set_tab_state(&json!({ "url": url, "account": { "name": account } })));
    }
    with(|page| {
        page.ready = true;
        page.url = url;
        page.account = account;
        page.email = email;
    });
}

fn view() -> Vec<Node> {
    let (ready, url, account, email, title, popups, command, history) = with(|p| (p.ready, p.url.clone(), p.account.clone(), p.email.clone(), p.title.clone(), p.popups.clone(), p.command, (p.can_go_back, p.can_go_forward)));
    if !ready {
        return vec![ui::loading()];
    }
    let Some(url) = url else {
        return vec![ui::page(
            ui::toolbar("Artifact", None),
            [ui::error_state("This isn't a claude.ai artifact", "The tab was opened without the address of an artifact. Click an artifact link in a chat to open one.", None)],
        )];
    };
    let name = if title.is_empty() { "Artifact" } else { title.as_str() };
    let mut actions = row().prop("gap", "s").prop("align", "center");
    if popups.last().is_some() {
        actions = actions.child(button("Close sign-in", "outline", false, || {
            with(|p| p.popups.pop());
        }).size("sm"));
    }
    let open_in = url.clone();
    actions = actions
        .child(icon_button("Back", &icons::CHEVRON_LEFT, || go("back")).disabled(!history.0))
        .child(icon_button("Forward", &icons::CHEVRON_RIGHT, || go("forward")).disabled(!history.1))
        .child(icon_button("Reload", &icons::ROTATE_CW, || go("reload")))
        .child(icon_button("Open in browser", &icons::EXTERNAL_LINK, move || host::open_url(&open_in)));
    let mut web = web_view("artifact")
        .prop("url", url.as_str())
        .prop("partition", account_key(account.as_deref()))
        .prop("fill", true)
        .on("onState", |event| {
            let state = WebState::from_event(event);
            let changed = with(|p| {
                (p.can_go_back, p.can_go_forward) = (state.can_go_back, state.can_go_forward);
                std::mem::replace(&mut p.title, state.title.clone()) != state.title
            });
            if let Some(signed_in) = signed_in_seen(&state) {
                prefs::note_claude_ai(&account_key(with(|p| p.account.clone()).as_deref()), signed_in);
            }
            if changed && !state.title.is_empty() {
                drop(host::set_tab_title(Some(&state.title)));
            }
        })
        .on("onPopup", |event| popup_opened(WebPopup::from_event(event)));
    match command {
        Some(("reload", token)) => web = web.prop("command", web_reload(false, token)),
        Some((action, token)) => web = web.prop("command", web_command(action, None, token)),
        None => {}
    }
    if !popups.is_empty() {
        web = web.prop("hidden", true);
    }
    let shown = popups.last().copied();
    let mut body = vec![web];
    body.extend(popups.iter().map(|&id| {
        let mut popup = web_view(&format!("popup-{id}")).prop("popup", id).prop("fill", true).on("onClose", move |_| with(|p| p.popups.retain(|&open| open != id)));
        if Some(id) != shown {
            popup = popup.prop("hidden", true);
        }
        popup
    }));
    vec![ui::page(toolbar_titled(title_with_context(name, &email), Some(actions)), body)]
}

/// Sends the web view `action` (back, forward or reload) once.
fn go(action: &'static str) {
    with(|p| {
        p.sent += 1;
        p.command = Some((action, p.sent));
    });
}

/// What a page that finished loading says of the account: signed in to claude.ai, or not (`signed_in_by`).
fn signed_in_seen(state: &WebState) -> Option<bool> {
    if state.loading || state.error.is_some() { None } else { signed_in_by(&state.url, &state.title) }
}

/// A window the page opened: Google and SSO sign-in come as one, shown over the artifact until it closes itself. A plain new
/// tab (a link that opens one) goes to the system browser, which is where its other links go too.
fn popup_opened(popup: WebPopup) {
    if popup.blocked {
        return;
    }
    match popup.popup {
        Some(id) => with(|p| p.popups.push(id)),
        None if popup.url.starts_with("https://") => host::open_url(&popup.url),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(nodes: Vec<Node>) -> String {
        nodes.into_iter().map(|node| ui::tree_json(node).to_string()).collect()
    }

    #[test]
    fn a_tab_without_an_artifact_link_says_so() {
        with(|p| *p = Page { ready: true, ..Page::default() });
        assert!(text_of(view()).contains("isn't a claude.ai artifact"));
    }

    #[test]
    fn the_web_view_keeps_the_accounts_cookies_apart() {
        with(|p| *p = Page { ready: true, url: Some("https://claude.ai/artifact/abc".into()), account: Some("Work".into()), ..Page::default() });
        let shown = text_of(view());
        assert!(shown.contains("\"partition\":\"work\""), "{shown}");
        assert!(shown.contains("https://claude.ai/artifact/abc"));
        with(|p| p.account = None);
        assert!(text_of(view()).contains("\"partition\":\"default\""));
    }

    fn at(url: &str, loading: bool) -> WebState {
        WebState { url: url.into(), loading, title: "Claude".into(), ..WebState::default() }
    }

    #[test]
    fn a_loaded_claude_page_says_whether_the_account_is_signed_in() {
        assert_eq!(signed_in_seen(&at("https://claude.ai/login", false)), Some(false));
        assert_eq!(signed_in_seen(&at("https://claude.ai/artifact/abc", false)), Some(true));
        assert_eq!(signed_in_seen(&WebState { title: "Sign in – Claude".into(), ..at("https://claude.ai/artifact/abc", false) }), Some(false));
        assert_eq!(signed_in_seen(&at("https://claude.ai/artifact/abc", true)), None, "still loading");
        assert_eq!(signed_in_seen(&at("https://accounts.google.com/", false)), None);
        assert_eq!(signed_in_seen(&WebState { error: Some("offline".into()), ..at("https://claude.ai/login", false) }), None);
    }

    fn button_props(shown: &str, label: &str) -> Value {
        let tree: Value = serde_json::from_str(shown).unwrap();
        fn find(node: &Value, label: &str) -> Option<Value> {
            if node["props"]["label"] == label {
                return Some(node["props"].clone());
            }
            node["children"].as_array()?.iter().find_map(|child| find(child, label))
        }
        find(&tree, label).unwrap_or_else(|| panic!("no {label} in {shown}"))
    }

    #[test]
    fn back_and_forward_follow_the_web_views_history_and_send_their_command() {
        with(|p| *p = Page { ready: true, url: Some("https://claude.ai/artifact/abc".into()), ..Page::default() });
        let shown = text_of(view());
        assert_eq!(button_props(&shown, "Back")["disabled"], true, "{shown}");
        assert_eq!(button_props(&shown, "Forward")["disabled"], true);
        with(|p| p.can_go_back = true);
        let shown = text_of(view());
        assert!(button_props(&shown, "Back").get("disabled").is_none());
        assert_eq!(button_props(&shown, "Forward")["disabled"], true);
        go("back");
        let shown = text_of(view());
        assert!(shown.contains("\"action\":\"back\"") && shown.contains("\"token\":1"), "{shown}");
        go("reload");
        let shown = text_of(view());
        assert!(shown.contains("\"action\":\"reload\"") && shown.contains("\"token\":2"), "{shown}");
    }
}

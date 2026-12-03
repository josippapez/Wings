//! The `artifact` view: one claude.ai artifact in a web view of its own, signed in as the Claude account of the chat it
//! was opened from. Its args and its saved state are `{ url, account: { name } }`.

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    host, task,
    ui::{self, Node, WebPopup, WebState, button, icons, icon_button, row, title_with_context, toolbar_titled, web_reload, web_view},
};

use crate::artifact::{account_key, artifact_link};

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
    reloads: u64,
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
    let url = pick["url"].as_str().and_then(artifact_link);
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
    let (ready, url, account, email, title, popups, reloads) = with(|p| (p.ready, p.url.clone(), p.account.clone(), p.email.clone(), p.title.clone(), p.popups.clone(), p.reloads));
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
        .child(icon_button("Reload", &icons::ROTATE_CW, || with(|p| p.reloads += 1)))
        .child(icon_button("Open in browser", &icons::EXTERNAL_LINK, move || host::open_url(&open_in)));
    let mut web = web_view("artifact")
        .prop("url", url.as_str())
        .prop("partition", account_key(account.as_deref()))
        .prop("fill", true)
        .on("onState", |event| {
            let state = WebState::from_event(event);
            let changed = with(|p| std::mem::replace(&mut p.title, state.title.clone()) != state.title);
            if changed && !state.title.is_empty() {
                drop(host::set_tab_title(Some(&state.title)));
            }
        })
        .on("onPopup", |event| popup_opened(WebPopup::from_event(event)));
    if reloads > 0 {
        web = web.prop("command", web_reload(false, reloads));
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
}

//! The `artifact` view: one claude.ai artifact in a web view of its own, signed in as the Claude account of the chat it
//! was opened from. Its args and its saved state are `{ url, account: { name } }`.

use std::cell::RefCell;

use serde_json::{Value, json};
use wings_plugin::{
    downloads, host, task,
    ui::{
        self, ExtensionButton, Node, WebDownload, WebPopup, WebState, badge, button, icons, icon_button, image, row, text, title_with_context, toolbar_titled, web_command, web_download,
        web_extension_action, web_reload, web_view,
    },
};

use crate::{
    artifact::{HOME, account_key, artifact_link, ask_here, authorize_link, chat_link, claude_page, signed_in_by},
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
    /// The buttons of the Browser's extensions for the artifact's page, and for each sign-in window's (Wings 0.2.168).
    extensions: Vec<ExtensionButton>,
    popup_extensions: Vec<(u64, Vec<ExtensionButton>)>,
    /// The last extension button clicked: the sign-in window it was for (none for the artifact), the extension, and its
    /// command's token.
    clicked: Option<(Option<u64>, String, u64)>,
    /// What the artifact's page downloaded (an export's file), and the last action sent on one (`reveal`, `open` or
    /// `cancel`, the download's id, and the command's token), whose refusal the red line under the toolbar says.
    downloads: downloads::List,
    download_action: Option<(&'static str, u64, u64)>,
    problem: Option<String>,
    /// The artifact the page shows or last showed, and its title when the page has told it: what "Ask Claude" is about.
    artifact: Option<(String, String)>,
    /// The chat address the page last went to, so the several states of one navigation ask once.
    asked: Option<String>,
    /// The page of the chat that opened this tab (`artifact::open_link`), which "Ask Claude" goes back to.
    opener: Option<String>,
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
        // Claude Code's sign-in page works once, while its sign-in waits: the tab comes back on claude.ai's start page.
        let kept = if authorize_link(url).is_some() { HOME } else { url.as_str() };
        drop(host::set_tab_state(&json!({ "url": kept, "account": { "name": account } })));
    }
    with(|page| {
        page.ready = true;
        page.artifact = url.clone().filter(|url| artifact_link(url).is_some()).map(|url| (url, String::new()));
        page.url = url;
        page.opener = args["opener"].as_str().map(str::to_owned);
        page.account = account;
        page.email = email;
    });
}

fn view() -> Vec<Node> {
    let (ready, url, account, email, title, popups, command, history) = with(|p| (p.ready, p.url.clone(), p.account.clone(), p.email.clone(), p.title.clone(), p.popups.clone(), p.command, (p.can_go_back, p.can_go_forward)));
    let clicked = with(|p| p.clicked.clone());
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
    // The extensions' buttons of what shows: the sign-in window over the artifact, or the artifact.
    let shown = popups.last().copied();
    let buttons = with(|p| match shown {
        Some(id) => p.popup_extensions.iter().find(|(of, _)| *of == id).map(|(_, buttons)| buttons.clone()).unwrap_or_default(),
        None => p.extensions.clone(),
    });
    for extension in &buttons {
        actions = actions.child(extension_button(extension, shown));
    }
    if popups.last().is_some() {
        actions = actions.child(button("Close sign-in", "outline", false, || {
            with(|p| p.popups.pop());
        }).size("sm"));
    }
    let open_in = url.clone();
    let list = with(|p| p.downloads.list.len());
    let (running, open) = with(|p| (p.downloads.running(), p.downloads.open));
    actions = actions
        .maybe(downloads::toggle(list, running, open, || with(|p| p.downloads.open = !p.downloads.open)))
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
            if asked_claude(&state) {
                return;
            }
            let changed = with(|p| {
                (p.can_go_back, p.can_go_forward) = (state.can_go_back, state.can_go_forward);
                p.extensions = state.extensions.clone();
                std::mem::replace(&mut p.title, state.title.clone()) != state.title
            });
            if let Some(signed_in) = signed_in_seen(&state) {
                prefs::note_claude_ai(&account_key(with(|p| p.account.clone()).as_deref()), signed_in);
            }
            if changed && !state.title.is_empty() {
                drop(host::set_tab_title(Some(&state.title)));
            }
        })
        .on("onPopup", |event| popup_opened(WebPopup::from_event(event)))
        // Without this the view downloads nothing, whatever the page asks for.
        .on("onDownload", |event| with(|p| p.downloads.heard(WebDownload::from_event(event))))
        .on("onResult", |event| {
            with(|p| {
                if p.download_action.is_some_and(|(_, _, sent)| event["token"].as_u64() == Some(sent)) {
                    p.problem = event["error"].as_str().map(str::to_owned);
                }
            })
        });
    // The artifact's last command, whichever came last of a move, an extension's click and a download's action: their
    // tokens only grow.
    let extension_click = clicked.as_ref().filter(|(of, _, _)| of.is_none()).map(|(_, id, token)| (*token, web_extension_action(id, *token)));
    let moved = command.map(|(action, token)| (token, if action == "reload" { web_reload(false, token) } else { web_command(action, None, token) }));
    let acted = with(|p| p.download_action).map(|(action, id, token)| (token, web_download(action, id, token)));
    if let Some((_, last)) = [moved, extension_click, acted].into_iter().flatten().max_by_key(|(token, _)| *token) {
        web = web.prop("command", last);
    }
    if !popups.is_empty() {
        web = web.prop("hidden", true);
    }
    let mut body = vec![web];
    body.extend(popups.iter().map(|&id| {
        let mut popup = web_view(&format!("popup-{id}"))
            .prop("popup", id)
            .prop("fill", true)
            .on("onState", move |event| {
                let buttons = WebState::from_event(event).extensions;
                with(|p| match p.popup_extensions.iter_mut().find(|(of, _)| *of == id) {
                    Some((_, was)) => *was = buttons,
                    None => p.popup_extensions.push((id, buttons)),
                });
            })
            .on("onClose", move |_| {
                with(|p| {
                    p.popups.retain(|&open| open != id);
                    p.popup_extensions.retain(|(of, _)| *of != id);
                })
            });
        if let Some((_, extension, token)) = clicked.as_ref().filter(|(of, _, _)| *of == Some(id)) {
            popup = popup.prop("command", web_extension_action(extension, *token));
        }
        if Some(id) != shown {
            popup = popup.prop("hidden", true);
        }
        popup
    }));
    let problem = with(|p| p.problem.clone());
    let page_top = toolbar_titled(title_with_context(name, &email), Some(actions));
    body.extend(with(|p| downloads_list(&p.downloads)));
    vec![ui::page(page_top, body.into_iter().chain(problem.map(|problem| ui::notice("danger", problem).key("problem"))))]
}

/// The list of downloads under the page, while it is open: a file an export made, how far it is, and Open, Show in Finder or
/// Stop for it, which Wings does when it hears the command from the click.
fn downloads_list(list: &downloads::List) -> Option<Node> {
    if !list.open || list.list.is_empty() {
        return None;
    }
    let rows = list.list.iter().take(downloads::SHOWN).map(|download| {
        let id = download.id;
        downloads::download_row(download, move |action| Box::new(move || act_on_download(id, action)))
    });
    Some(downloads::panel(list.list.len(), rows.collect(), || with(|p| p.downloads.clear()), || with(|p| p.downloads.open = false)))
}

/// Sends the artifact's web view the command that shows a download in Finder, opens it or stops it, once.
fn act_on_download(id: u64, action: &'static str) {
    with(|p| {
        p.sent += 1;
        p.problem = None;
        p.download_action = Some((action, id, p.sent));
    });
}

/// A button of an extension the Browser lends for the page of `view` (a sign-in window, or none for the artifact), as the
/// Browser draws it: its icon, or its name's first letter, and its badge beside it. Clicked, its popup opens over the page,
/// where it can fill a sign-in.
fn extension_button(extension: &ExtensionButton, view: Option<u64>) -> Node {
    let label = if extension.label.is_empty() { &extension.name } else { &extension.label };
    let glyph = match &extension.icon {
        Some(icon) => image(icon, &extension.name, 16, 16).prop("radius", 0),
        None => text(extension.name.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default()).prop("weight", "medium"),
    };
    let id = extension.id.clone();
    let button = Node::new("Button")
        .prop("variant", "ghost")
        .prop("label", label.as_str())
        .prop("title", label.as_str())
        .on("onClick", move |_| {
            with(|p| {
                p.sent += 1;
                p.clicked = Some((view, id.clone(), p.sent));
            })
        })
        .disabled(!extension.enabled)
        .key(format!("extension-{}", extension.id));
    match extension.badge.as_str() {
        "" => button.prop("size", "icon-sm").child(glyph),
        said => button.prop("size", "sm").child(row().prop("gap", "s").prop("align", "center").child(glyph).child(badge(said, Some("info")))),
    }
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

/// The artifact's page going to a claude.ai chat in this same view (its "Ask Claude" button, if that navigates): the view goes
/// back to the artifact, and the chat opens in Wings instead. True when it did, once for each such address.
fn asked_claude(state: &WebState) -> bool {
    let go_ask = with(|p| {
        if let Some(title) = artifact_link(&state.url).map(|_| &state.title) {
            let kept = p.artifact.take().filter(|(url, _)| *url == state.url).map(|(_, kept)| kept).unwrap_or_default();
            p.artifact = Some((state.url.clone(), if title.is_empty() || title == "Claude" { kept } else { title.clone() }));
        }
        if !chat_link(&state.url) {
            p.asked = None;
            return None;
        }
        if p.asked.as_deref() == Some(state.url.as_str()) {
            return Some(None);
        }
        let artifact = p.artifact.clone()?;
        p.asked = Some(state.url.clone());
        Some(Some((artifact, p.account.clone())))
    });
    match go_ask {
        Some(Some(((artifact, title), account))) => {
            go("back");
            ask_here(&artifact, &title, &state.url, json!({ "name": account }), with(|p| p.opener.clone()));
            true
        }
        Some(None) => true,
        None => false,
    }
}

/// A window the page opened: Google and SSO sign-in come as one, shown over the artifact until it closes itself. A plain new
/// tab (a link that opens one) goes to the system browser, which is where its other links go too.
fn popup_opened(popup: WebPopup) {
    if popup.blocked {
        return;
    }
    if chat_link(&popup.url) && let Some((artifact, title)) = with(|p| p.artifact.clone()) {
        return ask_here(&artifact, &title, &popup.url, json!({ "name": with(|p| p.account.clone()) }), with(|p| p.opener.clone()));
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

    /// The web view named `name` in `tree`.
    fn web_view_named(tree: &Value, name: &str) -> Option<Value> {
        if tree["type"] == "WebView" && tree["props"]["name"] == name {
            return Some(tree.clone());
        }
        tree.as_array().map(|all| all.iter().collect::<Vec<_>>()).unwrap_or_else(|| tree["children"].as_array().map(|all| all.iter().collect()).unwrap_or_default()).into_iter().find_map(|child| web_view_named(child, name))
    }

    fn bitwarden(badge: &str) -> Value {
        json!({ "id": "vault", "name": "Bitwarden Password Manager", "label": "Bitwarden", "icon": "ext-btn-vault", "badge": badge, "enabled": true })
    }

    #[test]
    fn the_browsers_extensions_show_in_the_toolbar_and_a_click_opens_one_over_what_shows() {
        with(|p| *p = Page { ready: true, url: Some("https://claude.ai/artifact/abc".into()), ..Page::default() });
        let (tree, handlers) = wings_plugin::ui::export(view());
                assert!(!tree.to_string().contains("Bitwarden"), "no button before the page says it has one");
        // The artifact's page tells its extensions' buttons with its state.
        let artifact = web_view_named(&tree, "artifact").unwrap();
        let state = json!({ "url": "https://claude.ai/login", "title": "Claude", "engine": "chromium", "extensions": [bitwarden("1")] });
        assert!(handlers.call(artifact["props"]["onState"].as_str().unwrap(), &state));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let shown = tree[0].to_string();
        let button = button_props(&shown, "Bitwarden");
        assert_eq!((button["title"].as_str(), button["size"].as_str()), (Some("Bitwarden"), Some("sm")), "with its badge");
        assert!(shown.contains(r#""src":"ext-btn-vault""#) && shown.contains(r#""text":"1""#), "{shown}");
        // A click sends the artifact's web view the command that clicks it, once.
        assert!(handlers.call(button["onClick"].as_str().unwrap(), &Value::Null));
        let tree = wings_plugin::ui::export(view()).0;
        assert_eq!(web_view_named(&tree, "artifact").unwrap()["props"]["command"], web_extension_action("vault", 1));
        // Back after it is the artifact's next command.
        go("back");
        let tree = wings_plugin::ui::export(view()).0;
        assert_eq!(web_view_named(&tree, "artifact").unwrap()["props"]["command"]["action"], "back");

        // A Google sign-in window over it: its own buttons show, and a click goes to it, where Bitwarden fills it.
        with(|p| p.popups.push(7));
        let (tree, handlers) = wings_plugin::ui::export(view());
                let popup = web_view_named(&tree, "popup-7").unwrap();
        let state = json!({ "url": "https://accounts.google.com/signin", "title": "Sign in", "engine": "chromium", "extensions": [bitwarden("")] });
        assert!(handlers.call(popup["props"]["onState"].as_str().unwrap(), &state));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let button = button_props(&tree[0].to_string(), "Bitwarden");
        assert_eq!(button["size"], "icon-sm", "the sign-in window's, with no badge");
        assert!(handlers.call(button["onClick"].as_str().unwrap(), &Value::Null));
        let tree = wings_plugin::ui::export(view()).0;
        assert_eq!(web_view_named(&tree, "popup-7").unwrap()["props"]["command"], web_extension_action("vault", 3));
        assert_eq!(web_view_named(&tree, "artifact").unwrap()["props"]["command"]["action"], "back", "not the artifact's");
        // Closed, its buttons go and the artifact's show again.
        assert!(handlers.call(web_view_named(&tree, "popup-7").unwrap()["props"]["onClose"].as_str().unwrap(), &Value::Null));
        assert!(with(|p| p.popup_extensions.is_empty()));
        assert_eq!(button_props(&wings_plugin::ui::export(view()).0[0].to_string(), "Bitwarden")["size"], "sm");
    }

    /// A view whose node has no `onDownload` downloads nothing (Wings' `Spec::downloads`), which is how an export from the
    /// artifact's page, a blob link the page clicks, vanished with only the page's own "File created" toast to show for it.
    #[test]
    fn the_artifacts_downloads_are_heard_listed_and_acted_on() {
        with(|p| *p = Page { ready: true, url: Some("https://claude.ai/artifact/abc".into()), ..Page::default() });
        let (tree, handlers) = wings_plugin::ui::export(view());
        let artifact = web_view_named(&tree, "artifact").unwrap();
        assert!(artifact["props"]["onDownload"].is_string(), "the view hears downloads, or Wings drops them");
        assert!(!tree.to_string().contains("Downloads"), "no button before there is a download");
        let started = json!({ "id": 4, "url": "blob:https://claude.ai/x", "name": "report.csv", "path": "/Users/me/Downloads/report.csv", "state": "progress", "received": 10, "total": 100 });
        assert!(handlers.call(artifact["props"]["onDownload"].as_str().unwrap(), &started));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let shown = tree[0].to_string();
        assert_eq!(button_props(&shown, "Downloads, 1 under way")["title"], "Hide downloads", "a new download opens the list");
        assert!(shown.contains("report.csv") && shown.contains("Stop downloading"), "{shown}");
        let done = json!({ "id": 4, "name": "report.csv", "path": "/Users/me/Downloads/report.csv", "state": "done", "received": 100, "total": 100 });
        assert!(handlers.call(web_view_named(&tree, "artifact").unwrap()["props"]["onDownload"].as_str().unwrap(), &done));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let shown = tree[0].to_string();
        assert!(shown.contains("Done"), "{shown}");
        // Show in Finder is the artifact's next command, sent once; its refusal is told under the toolbar.
        assert!(handlers.call(button_props(&shown, "Show in Finder")["onClick"].as_str().unwrap(), &Value::Null));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let artifact = web_view_named(&tree, "artifact").unwrap();
        assert_eq!(artifact["props"]["command"], web_download("reveal", 4, 1));
        assert!(handlers.call(artifact["props"]["onResult"].as_str().unwrap(), &json!({ "token": 1, "error": "The file isn't in Downloads any more" })));
        assert!(text_of(view()).contains("isn't in Downloads any more"));
    }

    /// Wings answering, and keeping every view it is asked to open and every address it is asked to open outside.
    fn wings() -> std::rc::Rc<RefCell<Vec<(String, Value)>>> {
        let calls = std::rc::Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        calls
    }

    fn on_artifact() {
        with(|p| *p = Page { ready: true, url: Some("https://claude.ai/artifact/abc".into()), account: Some("Work".into()), artifact: Some(("https://claude.ai/artifact/abc".into(), "Q3 deck".into())), ..Page::default() });
    }

    fn chats(calls: &std::rc::Rc<RefCell<Vec<(String, Value)>>>) -> (Vec<Value>, usize) {
        let calls = calls.borrow();
        (calls.iter().filter(|(m, _)| m == "openView").map(|(_, p)| p.clone()).collect(), calls.iter().filter(|(m, _)| m == "openUrl").count())
    }

    #[test]
    fn a_popup_to_a_claude_chat_opens_a_wings_chat_with_the_artifact_in_its_message_box() {
        let calls = wings();
        on_artifact();
        popup_opened(WebPopup { url: "https://claude.ai/new".into(), popup: None, ..WebPopup::default() });
        host::testing::settle();
        let (views, browser) = chats(&calls);
        assert_eq!(browser, 0, "not the system browser");
        assert_eq!(views.len(), 1, "{views:?}");
        assert_eq!((views[0]["id"].clone(), views[0]["newTab"].clone(), views[0]["after"].clone()), (json!("chat"), json!(true), json!("self")));
        assert_eq!(views[0]["args"], json!({ "account": { "name": "Work" }, "draft": "About this artifact: Q3 deck https://claude.ai/artifact/abc\n\n" }));
    }

    /// Wings answering every call, but `tellPage` with `told`; keeps every call.
    fn wings_telling(told: Result<Value, String>) -> std::rc::Rc<RefCell<Vec<(String, Value)>>> {
        let calls = std::rc::Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if method == "tellPage" { told.clone() } else { Ok(Value::Null) }
        });
        calls
    }

    fn named(calls: &std::rc::Rc<RefCell<Vec<(String, Value)>>>, method: &str) -> Vec<Value> {
        calls.borrow().iter().filter(|(m, _)| m == method).map(|(_, p)| p.clone()).collect()
    }

    #[test]
    fn ask_claude_on_an_artifact_a_chat_opened_goes_back_to_that_chat_with_the_artifact_for_its_message_box() {
        let calls = wings_telling(Ok(Value::Null));
        on_artifact();
        with(|p| p.opener = Some("chat:s1".into()));
        popup_opened(WebPopup { url: "https://claude.ai/new".into(), popup: None, ..WebPopup::default() });
        host::testing::settle();
        assert_eq!(named(&calls, "tellPage"), [json!({ "name": "chat:s1", "message": { "kind": "draft", "text": "About this artifact: Q3 deck https://claude.ai/artifact/abc\n\n" }, "write": false })]);
        assert_eq!(named(&calls, "showPage"), [json!({ "name": "chat:s1" })]);
        assert!(chats(&calls).0.is_empty(), "no new chat");
    }

    #[test]
    fn ask_claude_on_an_artifact_the_chat_closed_on_opens_a_new_chat() {
        let calls = wings_telling(Err("no page has that name".into()));
        on_artifact();
        with(|p| p.opener = Some("chat:s1".into()));
        popup_opened(WebPopup { url: "https://claude.ai/new".into(), popup: None, ..WebPopup::default() });
        host::testing::settle();
        let (views, _) = chats(&calls);
        assert_eq!(views.len(), 1, "{views:?}");
        assert_eq!(views[0]["args"]["draft"], "About this artifact: Q3 deck https://claude.ai/artifact/abc\n\n");
        assert!(named(&calls, "showPage").is_empty());
    }

    #[test]
    fn a_navigation_to_a_claude_chat_goes_back_and_opens_the_chat_once() {
        let calls = wings();
        on_artifact();
        let state = |url: &str| WebState { url: url.into(), title: "Claude".into(), ..WebState::default() };
        assert!(!asked_claude(&state("https://claude.ai/artifact/abc")));
        assert!(asked_claude(&state("https://claude.ai/chat/9?q=what+is+this%3F")));
        assert!(asked_claude(&state("https://claude.ai/chat/9?q=what+is+this%3F")), "the same navigation's next state");
        host::testing::settle();
        let (views, _) = chats(&calls);
        assert_eq!(views.len(), 1);
        assert_eq!(views[0]["args"]["draft"], "About this artifact: Q3 deck https://claude.ai/artifact/abc\n\nwhat is this?");
        assert_eq!(with(|p| p.command), Some(("back", 1)));
    }

    #[test]
    fn other_claude_pages_and_other_sites_go_where_they_went() {
        let calls = wings();
        on_artifact();
        for url in ["https://claude.ai/login", "https://claude.ai/login?next=%2Fnew", "https://claude.ai/artifact/other", "https://claude.ai/", "https://example.com/new"] {
            assert!(!asked_claude(&WebState { url: url.into(), ..WebState::default() }), "{url}");
        }
        popup_opened(WebPopup { url: "https://claude.ai/login?next=%2Fnew".into(), ..WebPopup::default() });
        popup_opened(WebPopup { url: "https://example.com/docs".into(), ..WebPopup::default() });
        popup_opened(WebPopup { url: "https://accounts.google.com/signin".into(), popup: Some(3), ..WebPopup::default() });
        host::testing::settle();
        let (views, browser) = chats(&calls);
        assert!(views.is_empty());
        assert_eq!(browser, 2, "the two plain links go to the system browser");
        assert_eq!(with(|p| p.popups.clone()), [3]);
        // From the start page (no artifact shown) a chat is claude.ai's to show.
        with(|p| p.artifact = None);
        assert!(!asked_claude(&WebState { url: "https://claude.ai/new".into(), ..WebState::default() }));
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

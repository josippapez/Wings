//! A browser page in a Wings tab: browser tabs with the agents' tab groups, and for the shown one back, forward and reload, an
//! address bar with suggestions from history, and the web page under them, which Wings draws with WebKit. Everything the page
//! keeps (history, settings) is in storage, so each page reads it itself.

use crate::{
    address::resolve,
    agent_page,
    claude_ai::{self, Artifact},
    downloads::{Download, Downloads},
    extension::{Staged, dialog_for},
    pane_chrome,
    history::{self, Entry},
    protocol::CLOSED,
    settings,
    start_page::{self, RECENT},
    tabs::{Profile, Tab, Tabs},
};
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use wings_plugin::{
    downloads,
    host::{self, AccountChoice, Stage},
    messages,
    task::spawn,
    ui::{
        Choice, Combobox, ExtensionButton, Node, WebDownload, WebPopup, WebState, actions as dialog_actions, badge, bar, button, combobox_submit, dialog, icon, icon_button, icons, image, menu,
        muted, notice, page_with, row, slot, stack, tab as strip_tab, tab_group, text, text_input, title, toast, web_certificate, web_download, web_extension_action, web_find,
        web_inspect, web_stop_find, web_view, web_zoom, WebFind,
    },
};

const SUGGESTIONS: usize = 6;
/// `set_tab_title` takes one line of at most 80 characters.
const TITLE_MAX: usize = 80;
/// The width of the start page's column, and of the toolbar over it.
const START_COLUMN: u32 = 720;

#[derive(Default)]
pub(crate) struct Page {
    pub tabs: Tabs,
    /// What the start page draws from: the terminals and the ports they listen on, the project, and the pages visited.
    panes: Vec<Value>,
    ports: Value,
    project: Value,
    visited: Vec<Entry>,
    busy: bool,
    problem: Option<String>,
    /// What clearing a site did, shown over the foot of the page: its tone and words.
    cleared: Option<(&'static str, String)>,
    /// What the tabs downloaded, and the tokens of the commands sent to a download (show it, open it, stop it), whose
    /// refusal shows in the red line.
    pub downloads: Downloads,
    download_tokens: Vec<u64>,
    /// A window the shown tab's page opened by itself, which wasn't opened: what the toast says of it.
    blocked: Option<String>,
    /// The title last given the Wings tab, so a repeat does nothing.
    titled: String,
    /// What was last kept with the Wings tab, and whether the saved tabs have been read yet (before that nothing is kept, so
    /// they aren't written over).
    saved: Option<Value>,
    restored: bool,
    /// What the page was opened with again before its saved tabs were read.
    waiting: Vec<OpenArgs>,
    /// The Claude accounts, whose profiles a page can be opened in.
    pub accounts: Vec<AccountChoice>,
}

/// What a change of a tab's view state asks the page to do.
#[derive(Debug, Default, PartialEq)]
struct Effects {
    /// A new title for the Wings tab: none for the view's own.
    title: Option<Option<String>>,
    /// A finished page for history.
    record: Option<(String, String)>,
    /// A new address to ask whether it is a store page.
    check_store: Option<String>,
}

impl Page {
    /// A page whose first tab is at `url` (blank for none), in `group` when an agent's.
    fn fresh(url: Option<&str>, group: Option<(&str, &str)>) -> Self {
        Self::fresh_with(url, group, None)
    }

    /// `fresh` for an agent's page whose tabs keep their cookies in `profile`.
    fn fresh_with(url: Option<&str>, group: Option<(&str, &str)>, profile: Option<Profile>) -> Self {
        Self { tabs: Tabs::new_with(url, group, profile), ..Self::default() }
    }

    pub fn active(&self) -> &Tab {
        self.tabs.active_tab()
    }

    pub fn active_id(&self) -> String {
        self.tabs.active.clone()
    }

    /// Sends the shown tab's view a command.
    pub fn send_active(&mut self, action: &str, url: Option<&str>) {
        let id = self.active_id();
        self.tabs.send(&id, action, url);
    }

    fn apply(&mut self, id: &str, new: WebState) -> Effects {
        let mut effects = Effects::default();
        let shown = self.tabs.active == id;
        let Some(tab) = self.tabs.get_mut(id) else { return effects };
        let moved = tab.state.url != new.url;
        // Not any change of its state: an extension's badge ended a wait for a load that hadn't begun.
        tab.loads += u64::from(moved || (new.loading && !tab.state.loading));
        if moved {
            tab.typed = None;
            tab.store = false;
            tab.added = None;
            tab.blocked = None;
            effects.check_store = (new.url.starts_with("http://") || new.url.starts_with("https://")).then(|| new.url.clone());
        }
        let finished = !new.loading && new.error.is_none() && !new.url.is_empty();
        if finished && tab.recorded != (new.url.clone(), new.title.clone()) {
            tab.recorded = (new.url.clone(), new.title.clone());
            effects.record = (!(tab.once && new.url == tab.start)).then(|| tab.recorded.clone());
        }
        tab.state = new;
        if shown {
            effects.title = self.title_effect();
        }
        effects
    }

    /// The Wings tab is named after the shown tab: a new title when it differs from the last, none for the view's own.
    fn title_effect(&mut self) -> Option<Option<String>> {
        let wanted: String = self.active().state.title.chars().take(TITLE_MAX).collect();
        (wanted != self.titled).then(|| {
            self.titled.clone_from(&wanted);
            (!wanted.is_empty()).then_some(wanted)
        })
    }

    /// What is to be kept with the Wings tab now: none when it is what was kept, or the saved tabs haven't been read yet.
    fn to_save(&mut self) -> Option<Value> {
        if !self.restored {
            return None;
        }
        let now = self.tabs.snapshot();
        (self.saved.as_ref() != Some(&now)).then(|| {
            self.saved = Some(now.clone());
            now
        })
    }

    /// Opens what the page was opened with (`url` and an agent's `group`) as a tab, unless it did so already: a page that is
    /// opened again at launch gets the same arguments.
    fn open_args(&mut self, args: &OpenArgs) {
        let sig = args.signature();
        if self.tabs.args_seen == sig {
            return;
        }
        self.tabs.args_seen = sig;
        if args.url.is_some() || args.group.is_some() {
            let group = args.group.as_ref().map(|(key, name)| (key.as_str(), name.as_str()));
            self.tabs.open_with(group, args.url.as_deref(), args.profile.clone());
            self.mark(args);
        }
    }

    /// The page, open already, was opened again: a tab of the person's own at the address and in the profile comes forward, or
    /// a new one opens. An empty tab it is left with takes the address.
    fn opened_again(&mut self, args: OpenArgs) {
        if !self.restored {
            return self.waiting.push(args);
        }
        let Some(url) = args.url.as_deref() else { return };
        let there = self.tabs.list.iter().find(|tab| tab.group.is_none() && !tab.blank && tab.url() == url && tab.profile == args.profile).map(|tab| tab.id.clone());
        if let Some(there) = there {
            return self.tabs.activate(&there);
        }
        let empty = self.tabs.active_tab();
        if empty.blank && empty.typed.is_none() {
            let id = empty.id.clone();
            self.tabs.active_mut().profile.clone_from(&args.profile);
            self.tabs.send(&id, "load", Some(url));
        } else {
            self.tabs.open_with(None, Some(url), args.profile.clone());
        }
        self.mark(&args);
    }

    /// Keeps with the tab just opened, the one shown, what else its args say of it.
    fn mark(&mut self, args: &OpenArgs) {
        if args.group.is_none() {
            let tab = self.tabs.active_mut();
            (tab.artifact, tab.once) = (args.artifact.clone(), args.once);
        }
    }
}

/// What a page is opened with: an address, and the group of the agent it is opened for.
#[derive(Default)]
struct OpenArgs {
    url: Option<String>,
    group: Option<(String, String)>,
    /// The profile the page opens in: the agent's Claude account's, or the one the plugin that opens it names.
    profile: Option<Profile>,
    /// It is an artifact, with the page of the chat that opens it, if any.
    artifact: Option<Artifact>,
    /// The address works once (a sign-in's).
    once: bool,
    /// Whether it was opened for a chat (`for`), to show beside it.
    for_chat: bool,
}

impl OpenArgs {
    fn from(args: Option<&Value>) -> Self {
        let engine = settings::engine().get();
        let Some(args) = args else { return Self::default() };
        let key = args["group"]["key"].as_str().filter(|key| !key.is_empty());
        let url = args["url"].as_str().and_then(|url| resolve(url, engine));
        Self {
            artifact: url.as_deref().filter(|_| args["artifact"].is_object()).map(|url| Artifact::new(args["artifact"]["chat"].as_str().map(str::to_owned), url)),
            once: args["once"] == true,
            url,
            group: key.map(|key| (key.to_owned(), args["group"]["name"].as_str().unwrap_or("Agent").to_owned())),
            profile: key.and_then(|_| agent_page::profile_of(&args["group"])).or_else(|| Profile::from_json(&args["profile"])),
            for_chat: args["for"].as_str().is_some_and(|chat| !chat.is_empty()),
        }
    }

    fn signature(&self) -> String {
        let profile = self.profile.as_ref().filter(|_| self.group.is_none()).map(|profile| format!("|{}", profile.partition)).unwrap_or_default();
        // An address that works once isn't kept, not even here.
        let url = self.url.as_deref().filter(|_| !self.once).unwrap_or_default();
        format!("{}|{url}{profile}", self.group.as_ref().map(|(key, _)| key.as_str()).unwrap_or_default())
    }
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

pub(crate) fn with<R>(change: impl FnOnce(&mut Page) -> R) -> R {
    PAGE.with(|page| change(&mut page.borrow_mut()))
}

/// Shows `error` in the page's red line, as a failed store add does.
pub(crate) fn problem(error: String) {
    with(|page| page.problem = Some(error));
}

/// How often agents' tabs are checked for being left unused.
const IDLE_CHECK_MS: u32 = 60_000;

thread_local! {
    /// Whether the idle check's timer runs: it does only while an agent has a tab here.
    static WATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Closes the agents' tabs nobody has used for as long as `settings::idle_minutes` says, never the tab shown. A tab the person
/// lent goes back to them instead. Gives how many went.
pub(crate) fn close_idle() -> usize {
    close_idle_after(settings::idle_minutes())
}

/// `close_idle` for a limit in minutes, 0 for never.
fn close_idle_after(minutes: u32) -> usize {
    // Never still counts the shown tab, so a later choice of a limit starts from now and not from a long time ago.
    let limit = if minutes == 0 { f64::INFINITY } else { f64::from(minutes) * 60_000.0 };
    let idle = with(|page| page.tabs.idle(host::now(), limit));
    for id in &idle {
        if with(|page| page.tabs.get(id).is_some_and(|tab| tab.borrowed)) {
            give_back(id);
        } else {
            close_tab(id);
        }
    }
    idle.len()
}

/// Starts the once-a-minute idle check when an agent has a tab and it isn't running; it stops itself when none is left.
fn watch_idle() {
    if WATCHING.with(Cell::get) || !with(|page| page.tabs.has_agent_tabs()) {
        return;
    }
    WATCHING.with(|watching| watching.set(true));
    spawn(async {
        loop {
            host::sleep(IDLE_CHECK_MS).await;
            close_idle();
            if !with(|page| page.tabs.has_agent_tabs()) {
                WATCHING.with(|watching| watching.set(false));
                return;
            }
        }
    });
}

/// The tabs changed: tell main what groups the page has, name the Wings tab after the tab shown, and keep the tabs.
pub(crate) fn tabs_changed() {
    watch_idle();
    agent_page::announce(false);
    if let Some(title) = with(Page::title_effect) {
        drop(host::set_tab_title(title.as_deref()));
    }
    if let Some(saved) = with(Page::to_save) {
        drop(host::set_tab_state(&saved));
    }
}

/// Closes a tab, and tells whoever waits for what it was asked that it won't answer.
pub(crate) fn close_tab(id: &str) {
    let tokens = with(|page| page.tabs.close(id));
    agent_page::closed(&tokens);
    tabs_changed();
}

/// Gives a tab the person lent an agent back to them, as it is.
pub(crate) fn give_back(id: &str) {
    with(|page| page.tabs.give_back(id));
    tabs_changed();
}

/// The person gives their own tab to the agent group `key`, which is their yes: it is lent without the agent asking.
fn give_to(id: &str, key: &str) {
    with(|page| {
        let name = page.tabs.group(key).map(|group| group.name.clone()).unwrap_or_default();
        page.tabs.lend(id, key, &name);
        page.tabs.touch(id, host::now());
    });
    tabs_changed();
}

fn select_tab(id: &str) {
    with(|page| {
        page.blocked = None;
        page.tabs.activate(id);
        page.tabs.touch(id, host::now());
    });
    tabs_changed();
    look_again();
}

/// A new tab in the profile of the one shown.
fn new_tab() {
    with(|page| {
        let profile = page.active().profile.clone();
        page.tabs.open_with(None, None, profile)
    });
    tabs_changed();
    look_again();
}

fn toggle_group(key: &str) {
    with(|page| {
        if let Some(group) = page.tabs.groups.iter_mut().find(|group| group.key == key) {
            group.collapsed = !group.collapsed;
        }
    });
    tabs_changed();
}

/// The part of a web page's address that names its site, as the person reads it (`localhost:4300`): none for the start
/// page and anything that isn't an `http` or `https` page, which keep nothing to clear.
fn site_name(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://").or_else(|| url.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let name = authority.rsplit_once('@').map_or(authority, |(_, after)| after);
    (!name.is_empty()).then(|| name.to_ascii_lowercase())
}

/// Removes the cookies and site data of the site of `url`, then loads the tab's page again, which shows it signed out. The host
/// only does it right after a click, so this runs in the click of the dialog's button.
fn clear_site(tab: String, url: String) {
    let name = site_name(&url).unwrap_or_default();
    let profile = with(|page| {
        page.cleared = None;
        let tab = page.tabs.get_mut(&tab)?;
        tab.clearing_site = None;
        tab.profile.clone()
    });
    spawn(async move {
        let result = match &profile {
            Some(profile) => host::web_data_clear_site_in(&profile.partition, &url).await,
            None => host::web_data_clear_site(&url).await,
        };
        with(|page| match result {
            Ok(_) => {
                page.tabs.send(&tab, "reload", None);
                page.cleared = Some(("success", format!("Cleared the data of {name}.")));
            }
            Err(error) => page.cleared = Some(("danger", error)),
        });
    });
}

/// Lending the shown tab: "Give to" each agent group of the page for a tab of the person's own, which is their yes, and "Take
/// back" for one an agent has. An agent's own tab has neither, and neither has one on a site kept from agents.
fn lending_items(page: &Page, tab: &Tab) -> Vec<Node> {
    let id = tab.id.clone();
    if tab.borrowed {
        let name = page.tabs.group_name(tab).unwrap_or("the agent");
        return vec![Node::new("Button").key("take-back").on("onClick", move |_| give_back(&id)).text(format!("Take back from {name}"))];
    }
    if tab.group.is_some() || tab.blank || tab.state.imported {
        return Vec::new();
    }
    let give = |group: &crate::tabs::Group| {
        let (id, key) = (id.clone(), group.key.clone());
        let name = if group.name.is_empty() { "Agent" } else { group.name.as_str() };
        Node::new("Button").key(format!("give-{}", group.key)).on("onClick", move |_| give_to(&id, &key)).text(format!("Give to {name}"))
    };
    page.tabs.groups.iter().map(give).collect()
}

/// Opens the shown page in another profile: as a tab of its own beside it, or an empty tab takes the profile.
pub(crate) fn open_in_profile(profile: Option<Profile>) {
    with(|page| {
        let tab = page.tabs.active_mut();
        if tab.blank {
            tab.profile = profile;
            return;
        }
        let url = tab.kept_url().to_owned();
        page.tabs.open_with(None, Some(&url), profile);
    });
    tabs_changed();
}

/// The most extensions with a button of their own in the pane's address row. The others are in its More menu: a row of them left
/// the address no room.
const PANE_EXTENSIONS: usize = 2;

/// The More menu. In the pane it has what its narrow row leaves out too.
fn site_menu(page: &Page, tab: &Tab, pane: bool) -> Option<Node> {
    let (asked, id) = (tab.state.url.clone(), tab.id.clone());
    let lending = lending_items(page, tab);
    let trigger = Node::new("Button").prop("variant", "ghost").prop("size", "icon-sm").prop("label", "More").prop("title", "More").child(wings_plugin::ui::icon(24, 2.0, &icons::ELLIPSIS).prop("size", 16));
    // WebKit is the fallback engine: its pages are inspected from Safari, which the app doesn't open for the person.
    let inspect = (!tab.blank && tab.state.engine != "webkit").then(|| Node::new("Button").key("inspect").on("onClick", |_| inspect()).text("Inspect"));
    let clear = site_name(&asked).map(|name| {
        Node::new("Button").key("clear-site").on("onClick", move |_| with(|page| {
            if let Some(tab) = page.tabs.get_mut(&id) {
                tab.clearing_site = Some(asked.clone());
            }
        })).text(format!("Clear data for {name}"))
    });
    let forward = (pane && tab.state.can_go_forward).then(|| Node::new("Button").key("forward").on("onClick", |_| command("forward")).text("Forward"));
    let settings = pane.then(|| Node::new("Button").key("settings").on("onClick", |_| drop(host::open_settings())).text("Browser settings"));
    let extensions = tab.state.extensions.iter().skip(if pane { PANE_EXTENSIONS } else { usize::MAX }).map(|extension| {
        let (id, said) = (extension.id.clone(), if extension.label.is_empty() { &extension.name } else { &extension.label });
        Node::new("Button").key(format!("extension-{id}")).on("onClick", move |_| open_extension(&id)).disabled(!extension.enabled).text(said.as_str())
    });
    let items: Vec<Node> = forward.into_iter().chain(extensions).chain(inspect).chain(clear).chain(lending).chain(settings).collect();
    (!items.is_empty()).then(|| menu(trigger, items, true))
}

/// Sends the shown tab's view a command of the person's own (find, zoom, a certificate choice, the inspector): the view
/// refuses one it can't do, as WebKit does, in the page's red line.
fn person_command(make: impl FnOnce(u64) -> Value) {
    with(|page| {
        page.problem = None;
        let id = page.active_id();
        if page.tabs.get(&id).is_some_and(|tab| tab.blank) {
            return;
        }
        let token = page.tabs.run(&id, make);
        page.tabs.active_mut().opening = token;
    });
}

/// Opens the engine's inspector for the shown page (Cmd-Opt-I).
fn inspect() {
    if with(|page| page.active().state.engine != "webkit") {
        person_command(web_inspect);
    }
}

/// The certificate notice's two buttons: open the site anyway, or give the load up and go back when there is a page to go back to.
fn certificate_choice(proceed: bool) {
    person_command(|token| web_certificate(proceed, token));
    if !proceed && with(|page| page.active().state.can_go_back) {
        command("back");
    }
}

/// The page's zoom, from Cmd-Option-+, Cmd-Option-- and Cmd-Option-0 (`bigger`, `smaller`, `reset`) or the zoom button.
fn zoom(step: &str) {
    let step = match step {
        "bigger" => "in",
        "smaller" => "out",
        _ => "reset",
    };
    person_command(|token| web_zoom(step, token));
}

/// What the find bar says of the search: "2 of 5", "Found" where the engine can't count, "No matches", nothing before one.
fn find_label(text: &str, found: Option<WebFind>) -> String {
    match (text.is_empty(), found) {
        (true, _) | (_, None) => String::new(),
        (false, Some(WebFind { matches: Some(0), .. })) | (false, Some(WebFind { matches: None, found: false, .. })) => "No matches".into(),
        (false, Some(WebFind { matches: Some(count), current, .. })) => format!("{} of {count}", current.max(1)),
        (false, Some(WebFind { matches: None, .. })) => "Found".into(),
    }
}

/// Searches the shown page for what is typed in the find bar, from the first match; an empty bar ends the search.
fn find_typed(text: String) {
    with(|page| page.tabs.active_mut().find = Some(text.clone()));
    if text.is_empty() {
        person_command(web_stop_find);
    } else {
        person_command(|token| web_find(&text, true, false, token));
    }
}

/// The next (or previous) match of what the find bar holds.
fn find_step(forward: bool) {
    if let Some(text) = with(|page| page.active().find.clone()).filter(|text| !text.is_empty()) {
        person_command(|token| web_find(&text, forward, true, token));
    }
}

/// Opens the find bar under the toolbar (Cmd-F) and gives it the keyboard, again when it is open already.
fn open_find() {
    with(|page| {
        let tab = page.tabs.active_mut();
        if !tab.blank {
            tab.find.get_or_insert_with(String::new);
            tab.find_focus += 1;
        }
    });
}

fn close_find() {
    if with(|page| page.tabs.active_mut().find.take().is_some()) {
        person_command(web_stop_find);
    }
}

/// The address field takes the keyboard (Cmd-L): a new field, which focuses as it appears.
fn focus_address() {
    with(|page| page.tabs.active_mut().address_focus += 1);
}

/// The person closes a tab, with its x or Cmd-W: the Browser closes with the last one.
fn close_by_person(id: &str) {
    if with(|page| page.tabs.list.len() <= 1) {
        drop(host::close_tab());
    } else {
        close_tab(id);
    }
}

/// The person closes every Browser tab from the settings page: this page goes with all of its own, and says how many.
pub(crate) fn close_page() {
    messages::tell(CLOSED, &with(|page| page.tabs.list.len()).into());
    drop(host::close_tab());
}

fn reopen_tab() {
    if with(|page| page.tabs.reopen()).is_some() {
        tabs_changed();
    }
}

/// The keys the page takes while it has the keyboard, in its toolbar or in a Chromium page: Wings binds most of them for its own
/// tabs, which the page gets first.
/// The text size keys (Cmd-Option-+, - and 0) zoom the web page and are among them: `onTextScale` hears them only while
/// Wings' part of the page has the keyboard, not the web page. Cmd-+, - and 0 zoom the whole window, the web page with it.
const SHORTCUTS: [&str; 15] = [
    "cmd-t", "cmd-w", "cmd-shift-t", "cmd-l", "cmd-r", "cmd-[", "cmd-]", "cmd-f", "cmd-g", "cmd-shift-g", "cmd-alt-i", "cmd-alt-=", "cmd-alt-shift-=", "cmd-alt--", "cmd-alt-0",
];

/// The keys of `SHORTCUTS` that act on the web page and leave the keyboard in it when pressed there: a find bar's step
/// moves along the page's matches, the rest zoom it, reload it or go back and forward.
const PAGE_KEYS: [&str; 9] = ["cmd-r", "cmd-[", "cmd-]", "cmd-g", "cmd-shift-g", "cmd-alt-=", "cmd-alt-shift-=", "cmd-alt--", "cmd-alt-0"];

fn shortcut(key: &str) {
    match key {
        "cmd-t" => {
            new_tab();
            focus_address();
        }
        "cmd-w" => close_by_person(&with(|page| page.active_id())),
        "cmd-shift-t" => reopen_tab(),
        "cmd-l" => focus_address(),
        "cmd-r" => command("reload"),
        "cmd-[" => command("back"),
        "cmd-]" => command("forward"),
        "cmd-f" => open_find(),
        "cmd-g" => find_step(true),
        "cmd-shift-g" => find_step(false),
        "cmd-alt-i" => inspect(),
        "cmd-alt-=" | "cmd-alt-shift-=" => zoom("bigger"),
        "cmd-alt--" => zoom("smaller"),
        "cmd-alt-0" => zoom("reset"),
        _ => {}
    }
}

/// The find bar under the toolbar: the text, "n of m", previous, next and close.
fn find_bar(tab: &Tab) -> Option<Node> {
    let text = tab.find.as_deref()?;
    let field = text_input("Find in page", text, find_typed)
        .prop("placeholder", "Find in page")
        .prop("autoFocus", true)
        .prop("submitOnEnter", true)
        .on("onKeyDown", |event| match event["key"].as_str() {
            Some("Enter") => find_step(event["shiftKey"] != true),
            Some("Escape") => close_find(),
            _ => {}
        })
        .key(format!("find-{}", tab.find_focus));
    let bar = row()
        .prop("grow", true)
        .prop("gap", "m")
        .prop("align", "center")
        .child(stack().prop("grow", true).child(field))
        .child(muted(find_label(text, tab.state.find)).prop("size", "small"))
        .child(icon_button("Previous match", &icons::CHEVRON_UP, || find_step(false)))
        .child(icon_button("Next match", &icons::CHEVRON_DOWN, || find_step(true)))
        .child(icon_button("Close find", &icons::CLOSE, close_find));
    Some(Node::new("Toolbar").key("find-bar").child(slot("children", bar)))
}

/// A notice under the toolbar, in a bar of its own so it keeps the toolbar's padding instead of touching the page's edges.
fn inset(key: &str, notice: Node) -> Node {
    Node::new("Toolbar").key(key).child(slot("children", stack().prop("grow", true).child(notice)))
}

/// That an agent has the tab emulate a phone, dark mode or no network, and Reset: without it the person saw a page that was
/// small or offline with nothing to say why.
fn emulated_notice(id: &str, set: &Value, mocked: usize, logged: usize) -> Node {
    let id = id.to_owned();
    let words = text(format!("An agent changed how this tab shows its page: {}.", emulated_words(set, mocked, logged)));
    let reset = button("Reset", "secondary", false, move || {
        with(|page| drop(page.tabs.run(&id, |token| json!({ "action": "emulate", "set": { "reset": true }, "token": token }))));
        with(|page| page.tabs.run(&id, |token| json!({ "action": "mock", "mocks": [], "token": token })));
        with(|page| page.tabs.run(&id, |token| json!({ "action": "logpoints", "points": [], "token": token })));
        with(|page| {
            page.tabs.get_mut(&id).into_iter().for_each(|tab| {
                tab.emulated = None;
                tab.mocked = 0;
                tab.logged = 0;
            })
        });
    });
    Node::new("Notice").prop("tone", "info").child(row().prop("gap", "m").prop("align", "center").prop("grow", true).child(stack().prop("grow", true).child(words)).child(reset))
}

/// What is emulated, in words: a size, dark mode, a network.
fn emulated_words(set: &Value, mocked: usize, logged: usize) -> String {
    let mut words = Vec::new();
    if let Some(view) = set["viewport"].as_object() {
        let kind = if view.get("mobile") == Some(&json!(true)) { " as on a phone" } else { "" };
        words.push(format!("{}x{}{kind}", view["width"], view["height"]));
    }
    for (key, name) in [("colorScheme", "colors"), ("contrast", "contrast"), ("reducedMotion", "motion"), ("forcedColors", "forced colors"), ("media", "media"), ("network", "network")] {
        if let Some(value) = set[key].as_str() {
            words.push(format!("{name} {value}"));
        }
    }
    if !set["cpu"].is_null() {
        words.push(format!("CPU {}x slower", set["cpu"]));
    }
    if !set["userAgent"].is_null() {
        words.push("another user agent".into());
    }
    if let (Some(latitude), Some(longitude)) = (set["geolocation"]["latitude"].as_f64(), set["geolocation"]["longitude"].as_f64()) {
        words.push(format!("location {latitude}, {longitude}"));
    }
    match mocked {
        0 => {}
        1 => words.push("fake responses for 1 address pattern".into()),
        n => words.push(format!("fake responses for {n} address patterns")),
    }
    match logged {
        0 => {}
        1 => words.push("logs at 1 line of its code".into()),
        n => words.push(format!("logs at {n} lines of its code")),
    }
    words.join(", ")
}

/// Over a claude.ai page in WebKit: what is in the way of its sign-in, and the way out, or Browser settings to download Chromium
/// first.
fn webkit_notice() -> Node {
    let switch = || {
        spawn(async {
            if host::web_engine_use("chromium").await.is_err() {
                drop(host::open_settings());
            }
        });
    };
    let words = text("claude.ai's sign-in works only with the Chromium engine.").prop("grow", true);
    let line = row().prop("gap", "s").prop("align", "center").child(words).child(button("Use Chromium", "secondary", false, switch).size("sm"));
    Node::new("Notice").prop("tone", "warn").child(line)
}

/// What the person has to choose when the site's certificate isn't valid: a notice that names the site and the reason, with
/// Go back and "Proceed to <site> (unsafe)". Never chosen for them: only these two buttons send the choice.
fn certificate_notice(site: &str, reason: &str) -> Node {
    Node::new("Notice")
        .prop("tone", "danger")
        .child(
            stack()
                .prop("gap", "s")
                .child(title(format!("The connection to {site} isn't private")))
                .child(text(reason))
                .child(
                    row()
                        .prop("gap", "s")
                        .prop("align", "center")
                        .child(button("Go back", "secondary", false, || certificate_choice(false)))
                        .child(button(format!("Proceed to {site} (unsafe)"), "destructive", false, || certificate_choice(true))),
                ),
        )
}

fn clear_site_dialog(tab: &Tab, url: &str) -> Node {
    let name = site_name(url).unwrap_or_default();
    let (go, id, close_id) = (url.to_owned(), tab.id.clone(), tab.id.clone());
    let cancel = move || with(|page| {
        if let Some(tab) = page.tabs.get_mut(&close_id) {
            tab.clearing_site = None;
        }
    });
    dialog(&format!("Clear data for {name}?"), 420, cancel.clone())
        .child(muted("This signs you out of it and removes what it stored. Other sites keep theirs."))
        .child(dialog_actions(Some(button("Cancel", "ghost", false, cancel)), [button("Clear", "destructive", false, move || clear_site(id.clone(), go.clone()))]))
}

pub(crate) fn command(action: &'static str) {
    with(|page| page.send_active(action, None));
}

/// Loads what is typed, or reloads the page when nothing was changed.
fn go() {
    let engine = settings::engine().get();
    with(|page| {
        let tab = page.tabs.active_mut();
        let typed = tab.typed.take().unwrap_or_else(|| tab.state.url.clone());
        if let Some(url) = resolve(&typed, engine) {
            page.send_active("load", Some(&url));
        }
    });
}

fn typed(text: String) {
    with(|page| {
        let tab = page.tabs.active_mut();
        if tab.typed.is_none() {
            tab.history = history::load();
        }
        tab.typed = Some(text);
    });
}

fn state(id: &str, new: WebState) {
    if claude_ai::went_to_chat(id, &new) {
        return;
    }
    claude_ai::note_signed_in(with(|page| page.tabs.get(id).and_then(|tab| tab.profile.clone())).as_ref(), &new);
    let effects = with(|page| page.apply(id, new));
    agent_page::changed();
    if let Some(title) = effects.title {
        drop(host::set_tab_title(title.as_deref()));
    }
    if let Some(saved) = with(Page::to_save) {
        drop(host::set_tab_state(&saved));
    }
    if let Some((url, title)) = effects.record {
        drop(history::add(&url, &title, host::now()));
    }
    if let Some(url) = effects.check_store {
        let id = id.to_owned();
        spawn(async move {
            let found = host::web_extension_store_page(&url).await.is_ok_and(|answer| !answer.is_null());
            with(|page| {
                if let Some(tab) = page.tabs.get_mut(&id) {
                    tab.store = found && tab.state.url == url;
                }
            });
        });
    }
}

/// Stages the extension of the store page the shown tab has. Called from the click, since the host only starts one right after.
fn stage_store() {
    let Some((id, url)) = with(|page| (!page.busy).then(|| (page.active_id(), page.active().state.url.clone()))) else {
        return;
    };
    with(|page| {
        page.busy = true;
        page.problem = None;
    });
    spawn(async move {
        let answer = host::web_extension_stage(Stage::Store(&url)).await;
        with(|page| {
            page.busy = false;
            match answer {
                Ok(staged) => {
                    if let Some(tab) = page.tabs.get_mut(&id) {
                        tab.staged = Staged::from_json(&staged);
                    }
                }
                Err(error) => page.problem = Some(error),
            }
        });
    });
}

fn add() {
    let Some((id, stage)) = with(|page| if page.busy { None } else { page.active().staged.as_ref().map(|staged| (page.active_id(), staged.stage.clone())) }) else {
        return;
    };
    with(|page| {
        page.busy = true;
        page.problem = None;
    });
    spawn(async move {
        let answer = host::web_extension_add(&stage).await;
        with(|page| {
            page.busy = false;
            match answer {
                Ok(_) => {
                    if let Some(tab) = page.tabs.get_mut(&id) {
                        tab.added = tab.staged.take().map(|staged| format!("Added {}. It is on for the pages you open now.", staged.name));
                    }
                }
                Err(error) => page.problem = Some(error),
            }
        });
    });
}

fn cancel() {
    if let Some(staged) = with(|page| {
        page.problem = None;
        page.tabs.active_mut().staged.take()
    }) {
        drop(host::web_extension_discard(&staged.stage));
    }
}

/// Clicks an extension's button for the shown tab: its popup opens under the button. From the click, which Wings needs.
fn open_extension(id: &str) {
    with(|page| {
        page.problem = None;
        let tab = page.active_id();
        let token = page.tabs.run(&tab, |token| web_extension_action(id, token));
        page.tabs.active_mut().opening = token;
    });
}

/// What a tab's command came to: a refused extension button, or a download that couldn't be shown or opened, says why in
/// the red line, and the rest are the agent's.
fn result_event(tab: &str, event: &Value) {
    let token = event["token"].as_u64();
    let download = with(|page| {
        let at = page.download_tokens.iter().position(|sent| Some(*sent) == token)?;
        page.download_tokens.remove(at);
        if let Some(error) = event["error"].as_str() {
            page.problem = Some(error.to_owned());
        }
        Some(())
    });
    if download.is_some() {
        return;
    }
    let refused = with(|page| {
        let mine = page.tabs.get(tab).is_some_and(|tab| tab.opening.is_some() && event["token"].as_u64() == tab.opening);
        let error = event["error"].as_str().filter(|_| mine).map(str::to_owned);
        if error.is_some() {
            page.problem = error;
        }
        mine
    });
    if !refused {
        agent_page::result(event);
    }
}

/// The page of `opener` opened a window: a tab of its own beside it, or for one it opened by itself, which wasn't opened,
/// a toast when the person is looking at that page.
fn popup_opened(opener: &str, popup: WebPopup) {
    if popup.blocked {
        with(|page| {
            let site = page.tabs.get(opener).and_then(|tab| site_name(&tab.state.url));
            if let Some(tab) = page.tabs.get_mut(opener) {
                tab.blocked = Some(popup.url.clone());
            }
            if page.tabs.active == opener {
                let from = site.map_or_else(String::new, |site| format!(" from {site}"));
                page.blocked = Some(format!("Blocked a pop-up{from} that opened without a click. Click its link or button to open it."));
            }
        });
        agent_page::changed();
        return;
    }
    if claude_ai::opened_chat(opener, &popup.url) {
        return;
    }
    if with(|page| page.tabs.open_from(opener, &popup.url, popup.popup, popup.background)).is_some() {
        tabs_changed();
    }
}

/// A view of `tab` told how a download goes: a new one the person started opens the list under the page, and so does one in
/// a page drawn in its chat's pane, where the person watches Claude's tab and has no toolbar to ask for the list. One `rerouted`
/// (Wings handed it to this view as the one that started it is gone) is kept only if the page heard of it before, so a
/// download is never put in another tab's or agent's list.
fn downloaded(tab: &str, event: WebDownload, rerouted: bool) {
    with(|page| {
        if rerouted && !page.downloads.list.iter().any(|known| known.event.id == event.id) {
            return;
        }
        let (group, imported, profile) = page.tabs.get(tab).map_or((None, false, None), |tab| (tab.group.clone(), tab.state.imported, tab.profile.clone()));
        if page.downloads.heard(tab, group.as_deref(), imported, profile, event) && (group.is_none() || agent_page::in_pane()) {
            page.downloads.open = true;
        }
    });
}

/// Shows a download in Finder, opens it or stops it, by a command to its tab's view or, with that tab gone, another's of
/// the same profile: Wings finds a download only among the downloads of the view's profile.
fn act_on_download(tab: &str, id: u64, action: &'static str) {
    with(|page| {
        let profile = page.downloads.list.iter().find(|download| download.event.id == id).and_then(|download| download.profile.clone());
        let carries = |tab: &Tab| !tab.blank && tab.profile == profile;
        let via = page.tabs.get(tab).filter(|tab| carries(tab)).or_else(|| page.tabs.list.iter().find(|tab| carries(tab))).map(|tab| tab.id.clone());
        let Some(via) = via else {
            page.problem = Some("Open a page in a tab of the same account first: the download is acted on through it.".into());
            return;
        };
        page.problem = None;
        if let Some(token) = page.tabs.run(&via, |token| web_download(action, id, token)) {
            page.download_tokens.push(token);
        }
    });
}

/// The toolbar's button that shows and hides the downloads, with how many are under way: none before the page downloads.
fn downloads_button(page: &Page) -> Option<Node> {
    downloads::toggle(page.downloads.list.len(), page.downloads.running(), page.downloads.open, || with(|page| page.downloads.open = !page.downloads.open))
}

/// The list of downloads under the page, while it is open: each with its name, how far it is, and what can be done to it.
fn downloads_list(page: &Page) -> Option<Node> {
    if !page.downloads.open || page.downloads.list.is_empty() {
        return None;
    }
    let rows = page.downloads.list.iter().take(downloads::SHOWN).map(download_row).collect();
    Some(downloads::panel(page.downloads.list.len(), rows, || with(|page| page.downloads.clear()), || with(|page| page.downloads.open = false)))
}

fn download_row(download: &Download) -> Node {
    let (id, tab) = (download.event.id, download.tab.clone());
    downloads::download_row(&download.event, move |action| {
        let tab = tab.clone();
        Box::new(move || act_on_download(&tab, id, action))
    })
}

/// An extension's button in the toolbar, and in the address row of a page in a chat's pane: its icon, with its badge
/// beside it as a count is on a header button, and its label as the tooltip.
pub fn extension_button(extension: &ExtensionButton) -> Node {
    let label = if extension.label.is_empty() { &extension.name } else { &extension.label };
    let glyph = match &extension.icon {
        Some(icon) => image(icon, &extension.name, 16, 16).prop("radius", 0),
        // An extension with no picture at all: the first letter of its name.
        None => text(extension.name.chars().next().map(|first| first.to_uppercase().to_string()).unwrap_or_default()).prop("weight", "medium"),
    };
    let id = extension.id.clone();
    let button = Node::new("Button")
        .prop("variant", "ghost")
        .prop("label", label.as_str())
        .prop("title", label.as_str())
        .on("onClick", move |_| open_extension(&id))
        .disabled(!extension.enabled)
        .key(format!("extension-{}", extension.id));
    match extension.badge.as_str() {
        "" => button.prop("size", "icon-sm").child(glyph),
        said => button.prop("size", "sm").child(row().prop("gap", "s").prop("align", "center").child(glyph).child(badge(said, Some("info")))),
    }
}

fn address(tab: &Tab) -> Node {
    let focus = tab.address_focus;
    let options = tab
        .typed
        .as_deref()
        .map(|typed| {
            history::suggest(&tab.history, typed, SUGGESTIONS)
                .into_iter()
                .map(|entry| match entry.title.is_empty() {
                    true => Choice { value: entry.url.clone(), label: entry.url.clone(), detail: None },
                    false => Choice { value: entry.url.clone(), label: entry.title.clone(), detail: Some(entry.url.clone()) },
                })
                .collect()
        })
        .unwrap_or_default();
    let field = Combobox {
        label: "Address",
        placeholder: "Search or enter an address",
        value: tab.typed.clone().unwrap_or_else(|| crate::address::shown_file(&tab.state.url).unwrap_or_else(|| tab.state.url.clone())),
        query: None,
        options,
        // Only while something is typed: after Enter, or with the page's own address in the field, there is nothing to submit.
        empty: if tab.typed.is_some() { "Press Enter to search or go" } else { "" },
        auto_focus: focus > 0,
    };
    let field = combobox_submit(
        field,
        |text| {
            if let Some(text) = text {
                typed(text);
            }
        },
        |url| with(|page| {
            page.tabs.active_mut().typed = None;
            page.send_active("load", Some(url));
        }),
        |key| match key {
            "Enter" => go(),
            "Escape" => with(|page| page.tabs.active_mut().typed = None),
            _ => {}
        },
    );
    // A new field for each Cmd-L, which takes the keyboard as it appears.
    if focus > 0 { field.key(format!("address-{focus}")) } else { field }
}

/// What the start page shows now, and a look at the ports again: a server started since the tab opened comes in.
fn look_again() {
    if !with(|page| page.active().blank) {
        return;
    }
    spawn(async {
        let ports = host::ports().await.unwrap_or(Value::Null);
        let project = host::project().await.unwrap_or(Value::Null);
        with(|page| {
            page.ports = ports;
            page.project = project;
            page.visited = history::load();
        });
    });
}

fn open_from_start(url: &str) {
    with(|page| page.send_active("load", Some(url)));
}

/// The strip above the address, on one line: each agent's group, its label in a tone of its own and then its tabs, which a
/// click on the label folds, then the person's own tabs, then New tab.
fn tab_strip(page: &Page) -> Node {
    const TONES: [&str; 4] = ["info", "accent", "success", "warning"];
    let tab = |tab: &Tab| strip_tab(&tab.id, &tab.label(), &tab.state.url, tab.id == page.tabs.active, tab.state.loading, tab.group.as_deref());
    let mut children = Vec::new();
    for (index, group) in page.tabs.groups.iter().enumerate() {
        let tabs = page.tabs.of(&group.key);
        let name = if group.name.is_empty() { "Agent" } else { group.name.as_str() };
        children.push(tab_group(&group.key, name, TONES[index % TONES.len()], group.collapsed, tabs.len()));
        children.extend(tabs.into_iter().map(tab));
    }
    children.extend(page.tabs.of("").into_iter().map(tab));
    wings_plugin::ui::tab_strip("Tabs", children, select_tab, close_by_person, new_tab, toggle_group)
}

/// A tab's web view: every tab keeps its own, the shown one drawn and the others kept made and hidden, so a background tab goes
/// on loading and an agent's tab, kept live too, can be read and shot. The key is the view's name in the page.
fn web(tab: &Tab, shown: bool, keep: bool) -> Node {
    let (state_id, result_id, popup_id, close_id, download_id) = (tab.id.clone(), tab.id.clone(), tab.id.clone(), tab.id.clone(), tab.id.clone());
    let mut web = web_view(&format!("tab-{}", tab.id))
        .key(format!("web-{}", tab.id))
        .prop("fill", true)
        .prop("url", tab.start.as_str())
        .prop("keepData", keep)
        .on("onState", move |event| state(&state_id, WebState::from_event(event)))
        .on("onResult", move |event| result_event(&result_id, event))
        .on("onPopup", move |event| popup_opened(&popup_id, WebPopup::from_event(event)))
        .on("onClose", move |_| close_tab(&close_id))
        .on("onDownload", move |event| downloaded(&download_id, WebDownload::from_event(event), event["rerouted"] == true));
    if let Some(popup) = tab.popup {
        web = web.prop("popup", popup);
    }
    if let Some(profile) = &tab.profile {
        web = web.prop("partition", profile.partition.as_str());
    }
    if !shown {
        web = web.prop("hidden", true);
    }
    if tab.group.is_some() {
        web = web.prop("live", true);
    }
    if !tab.commands.is_empty() {
        web = web.prop("command", Value::Array(tab.commands.clone()));
    }
    web
}

/// Lucide's `arrow-left`.
const ARROW_LEFT: [&str; 2] = ["m12 19-7-7 7-7", "M19 12H5"];

/// The width under which the opener bar's chip and button take a line each.
const OPENER_BAR_NARROW: f64 = 380.0;

/// The line over the toolbar of a chat's Browser shown as a tab of its own: the chip of the chat it belongs to, and Back beside the
/// chat. A line of its own, so the address keeps the toolbar's width in a narrow tab.
fn opener_bar(chat: &str, working: bool) -> Node {
    let back = || {
        button("Back beside the chat", "outline", false, || drop(host::move_beside_opener()))
            .size("sm")
            .prop("label", "Back beside the chat")
            .prop("title", "Put the Browser back in the pane beside its chat, and go to the chat")
            .key("back-beside")
    };
    let line = row().prop("gap", "s").prop("align", "center").prop("justify", "between").child(chat_chip(chat, working)).child(back());
    // Too narrow for both on one line, they go one over the other.
    let stacked = stack().prop("gap", "xs").child(chat_chip(chat, working)).child(back());
    bar("bottom", [wings_plugin::ui::by_width(OPENER_BAR_NARROW, line, stacked)]).key("opener-bar")
}

/// The chat this page was opened beside: its title, after its working spinner while Claude works there (drawn in the
/// app's layer, so a step never draws the page). A click goes to the chat and leaves the page here.
fn chat_chip(chat: &str, working: bool) -> Node {
    let mark = if working { wings_plugin::ui::spinner() } else { icon(24, 2.0, &ARROW_LEFT).prop("size", 12) };
    Node::new("Button")
        .prop("variant", "secondary")
        .prop("size", "sm")
        .prop("label", format!("Go to {chat}"))
        .prop("title", format!("Go to the chat this Browser was opened beside: {chat}"))
        .on("onClick", |_| drop(host::show_opener()))
        .child(row().prop("gap", "xs").prop("align", "center").child(mark).child(text(chat).prop("size", "small").prop("truncate", true)))
        .key("chat-chip")
}

fn view() -> Vec<Node> {
    let keep = settings::keep_data().get();
    PAGE.with(|page| {
        let page = page.borrow();
        let tab = page.active();
        let state = &tab.state;
        // Shown as a tab of its own, the page Claude opened for a chat leads back to it.
        let opener = agent_page::opener();
        // In the toolbar's children, which take the width the title would leave, so the address field grows with the tab.
        let nav = row()
            .prop("grow", true)
            .prop("gap", "xs")
            .prop("align", "center")
            .child(icon_button("Back", &icons::CHEVRON_LEFT, || command("back")).disabled(!state.can_go_back))
            .child(icon_button("Forward", &icons::CHEVRON_RIGHT, || command("forward")).disabled(!state.can_go_forward))
            .child(if state.loading { icon_button("Stop", &icons::CLOSE, || command("stop")) } else { icon_button("Reload", &icons::REFRESH_CW, || command("reload")) })
            .child(stack().prop("grow", true).child(address(tab)))
            .child(pane_chrome::profile_menu(tab, &page.accounts));
        let store = || tab.store.then(|| button("Add to Wings", "secondary", page.busy, stage_store).size("sm"));
        let zoomed = || (state.zoom != 100 && state.zoom != 0 && !tab.blank).then(|| Node::new("Button").key("zoom").prop("variant", "ghost").prop("size", "sm").prop("label", format!("{}%", state.zoom)).prop("title", "Reset zoom").on("onClick", |_| zoom("reset")).text(format!("{}%", state.zoom)));
        let actions = row()
            .prop("gap", "s")
            .prop("align", "center")
            .maybe(store())
            .children(state.extensions.iter().map(extension_button))
            .maybe(downloads_button(&page))
            .maybe((!agent_page::opened_for()).then(|| {
                if agent_page::popped() {
                    icon_button("Put back in a tab", &icons::MINIMIZE_2, agent_page::pop_button_action)
                } else {
                    icon_button("Pop out into a window", &icons::EXTERNAL_LINK, agent_page::pop_button_action)
                }
            }))
            .maybe(zoomed())
            .maybe(site_menu(&page, tab, false))
            .child(icon_button("Browser settings", &icons::SETTINGS, || drop(host::open_settings())));
        let problem = if tab.staged.is_none() { page.problem.as_deref() } else { None };
        // Drawn in its chat's pane, the page has a narrower address row in place of the toolbar.
        let pane = agent_page::in_pane();
        let chrome = if pane {
            let rest = store().into_iter().chain(state.extensions.iter().take(PANE_EXTENSIONS).map(extension_button)).chain(downloads_button(&page)).chain(zoomed()).chain(site_menu(&page, tab, true));
            pane_chrome::address_row(tab, &page.accounts, address(tab), rest)
        } else {
            Node::new("Toolbar").child(slot("children", nav)).child(slot("actions", actions))
        };
        let top = [
            opener.as_ref().map(|(chat, working)| opener_bar(chat, *working)),
            Some(if pane { pane_chrome::strip(tab_strip(&page)) } else { tab_strip(&page) }),
            Some(chrome),
            state.certificate.as_ref().map(|(site, reason)| inset("certificate", certificate_notice(site, reason))),
            crate::claude_ai::stuck_in_webkit(state).then(|| inset("webkit", webkit_notice())),
            state.auth.as_deref().map(|site| inset("auth", notice("info", format!("{site} asks for a name and a password: answer in the sheet over this window.")))),
            state.error.as_deref().filter(|_| state.certificate.is_none()).map(|error| inset("error", notice("danger", error))),
            find_bar(tab),
            problem.map(|problem| inset("problem", notice("danger", problem))),
            tab.added.as_deref().map(|added| inset("added", notice("success", added))),
            (tab.emulated.is_some() || tab.mocked + tab.logged > 0).then(|| inset("emulated", emulated_notice(&tab.id, tab.emulated.as_ref().unwrap_or(&Value::Null), tab.mocked, tab.logged))),
            agent_page::handoff_banner(),
        ];
        let cleared = page.cleared.as_ref().map(|(tone, words)| toast(tone, words.as_str(), || with(|page| page.cleared = None)).key("cleared"));
        let blocked = page.blocked.as_ref().map(|words| toast("warn", words.as_str(), || with(|page| page.blocked = None)).key("blocked"));
        let toasts = cleared.into_iter().chain(blocked);
        // Every tab with a page keeps its view, whichever is shown.
        let webs = page.tabs.list.iter().filter(|other| !other.blank).map(|other| web(other, other.id == tab.id, keep));
        let list = downloads_list(&page);
        if tab.blank {
            let servers = start_page::servers(&page.ports, &page.panes, &page.project);
            let recent = start_page::recent(&page.visited, &servers, RECENT);
            let body = start_page::view(&servers, &recent, open_from_start);
            return vec![page_with(top.into_iter().flatten(), std::iter::once(body).chain(webs).chain(list)).prop("column", START_COLUMN).toasts(toasts).shortcuts(&SHORTCUTS, shortcut).keeps_page_keys(&PAGE_KEYS).on_text_scale(zoom)];
        }
        let dialog = tab.staged.as_ref().map(|staged| dialog_for(staged, page.busy, page.problem.as_deref(), cancel, add));
        let ask = tab.clearing_site.as_deref().map(|url| clear_site_dialog(tab, url));
        let foot = (pane && tab.group.is_some()).then(|| pane_chrome::foot(tab.taken_over));
        vec![page_with(top.into_iter().flatten(), webs.chain(foot).chain(list).chain(dialog).chain(ask)).toasts(toasts).shortcuts(&SHORTCUTS, shortcut).keeps_page_keys(&PAGE_KEYS).on_text_scale(zoom)]
    })
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    let args = host::view_args();
    let opened = OpenArgs::from(args.as_ref());
    let group = opened.group.as_ref().map(|(key, name)| (key.as_str(), name.as_str()));
    with(|page| {
        *page = Page::fresh_with(opened.url.as_deref(), group, opened.profile.clone());
        page.tabs.args_seen = opened.signature();
        page.tabs.blank_profile = opened.profile.clone().filter(|_| opened.for_chat);
        page.mark(&opened);
    });
    host::on_view_args(|args| {
        with(|page| page.opened_again(OpenArgs::from(Some(args))));
        tabs_changed();
    });
    spawn(async {
        let accounts = host::accounts().await.unwrap_or_default();
        with(|page| page.accounts = accounts);
    });
    host::on_panes(|list| with(|page| page.panes = list.to_vec()));
    host::on_focus(|focused| {
        if focused {
            look_again();
        }
    });
    look_again();
    agent_page::start(args.as_ref());
    // The tabs and groups kept with the Wings tab win over the address it was opened with, which opens as one more tab unless
    // this is that tab being opened again.
    spawn(async move {
        let saved = host::tab_state().await.unwrap_or(Value::Null);
        with(|page| {
            if page.tabs.restore(&saved) {
                page.open_args(&opened);
            }
            page.restored = true;
            for args in std::mem::take(&mut page.waiting) {
                page.opened_again(args);
            }
        });
        tabs_changed();
    });
    wings_plugin::run_filled(view);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use wings_plugin::ui::web_command;

    fn loaded(url: &str, title: &str) -> WebState {
        WebState { url: url.into(), title: title.into(), ..WebState::default() }
    }

    /// A page with one tab of the person's own at `url` (blank for none), which has loaded `url` when it has one.
    fn only(url: Option<&str>) {
        with(|page| *page = Page::fresh(url, None));
        if let Some(url) = url {
            with(|page| page.tabs.active_mut().state = loaded(url, ""));
        }
    }

    fn shown<R>(read: impl FnOnce(&Tab) -> R) -> R {
        with(|page| read(page.active()))
    }

    /// The hint under the address field is for text being typed: with the loaded page's address in the field, and after
    /// Enter has submitted what was typed, it isn't there.
    /// An extension's badge, or any other change of the view's state, ended the wait for a load that hadn't begun.
    #[test]
    fn what_a_tab_emulates_is_said_in_words() {
        assert_eq!(emulated_words(&json!({ "viewport": { "width": 390, "height": 844, "mobile": true, "touch": true }, "colorScheme": "dark", "network": "offline", "cpu": 4 }), 0, 0), "390x844 as on a phone, colors dark, network offline, CPU 4x slower");
        assert_eq!(emulated_words(&json!({ "viewport": { "width": 800, "height": 600, "mobile": false }, "userAgent": "X" }), 0, 0), "800x600, another user agent");
        // A fake location and fake responses are told too: the page shows what isn't so.
        assert_eq!(emulated_words(&json!({ "geolocation": { "latitude": 48.8584, "longitude": 2.2945, "accuracy": 10 } }), 2, 0), "location 48.8584, 2.2945, fake responses for 2 address patterns");
        assert_eq!(emulated_words(&Value::Null, 1, 3), "fake responses for 1 address pattern, logs at 3 lines of its code");
    }

    #[test]
    fn only_a_load_counts_as_one_begun() {
        with(|page| *page = Page::default());
        let loads = || with(|page| page.tabs.get("t1").unwrap().loads);
        with(|page| page.tabs.get_mut("t1").unwrap().state.url = "https://mine.com/".into());
        let state = |loading: bool, url: &str| WebState { url: url.into(), loading, can_go_back: true, ..WebState::default() };
        with(|page| drop(page.apply("t1", state(false, "https://mine.com/"))));
        assert_eq!(loads(), 0, "it can go back now");
        with(|page| drop(page.apply("t1", state(true, "https://mine.com/"))));
        with(|page| drop(page.apply("t1", state(false, "https://mine.com/"))));
        assert_eq!(loads(), 1, "loaded again");
        with(|page| drop(page.apply("t1", state(false, "https://mine.com/next"))));
        assert_eq!(loads(), 2, "another address");
    }

    #[test]
    fn the_address_hint_shows_while_typing_and_not_once_the_page_is_loaded() {
        let hint = |tab: &Tab| wings_plugin::ui::tree_json(address(tab)).to_string().contains("Press Enter to search or go");
        let mut page = Page::default();
        page.apply("t1", loaded("https://a.com/", "A"));
        assert!(!hint(page.active()), "a loaded page's address is not a search");
        page.tabs.active_mut().typed = Some("zzz-no-history-match".into());
        assert!(hint(page.active()), "typing something nothing matches");
        page.tabs.active_mut().typed = None;
        assert!(!hint(page.active()), "after Enter or Escape");
    }

    fn drawn() -> String {
        wings_plugin::ui::export(view()).0.to_string()
    }

    #[test]
    fn a_web_page_has_a_clear_data_menu_item_that_asks_first_and_the_start_page_has_none() {
        only(Some("http://localhost:4300/app"));
        let now = drawn();
        assert!(now.contains("\"Menu\"") && now.contains("Clear data for localhost:4300"), "{now}");
        assert!(!now.contains("Clear data for localhost:4300?"), "it asks only once chosen: {now}");
        with(|page| page.tabs.active_mut().clearing_site = Some("http://localhost:4300/app".into()));
        let now = drawn();
        for shown in ["\"Dialog\"", "Clear data for localhost:4300?", "This signs you out of it and removes what it stored. Other sites keep theirs.", "\"Cancel\"", "\"destructive\""] {
            assert!(now.contains(shown), "{shown} is not in {now}");
        }
        only(None);
        let now = drawn();
        assert!(!now.contains("Clear data for") && !now.contains("\"More\""), "{now}");
    }

    #[test]
    fn confirming_clears_the_page_site_only_then_reloads_and_says_so_in_a_toast() {
        let asked = std::rc::Rc::new(RefCell::new(Vec::new()));
        let seen = asked.clone();
        wings_plugin::host::testing::answer(move |method, params| {
            seen.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        only(Some("https://app.example.com/inbox?x=1"));
        clear_site("t1".into(), "https://app.example.com/inbox?x=1".into());
        wings_plugin::host::testing::settle();
        assert_eq!(*asked.borrow(), [("webData".to_owned(), serde_json::json!({ "action": "clearSite", "url": "https://app.example.com/inbox?x=1" }))]);
        assert!(shown(|tab| tab.commands.iter().any(|command| command["action"] == "reload")));
        // In an account's profile, only that profile's goes.
        with(|page| page.tabs.active_mut().profile = Some(Profile::of_account(Some("Work"))));
        clear_site("t1".into(), "https://app.example.com/".into());
        wings_plugin::host::testing::settle();
        assert_eq!(asked.borrow().last().unwrap().1["partition"], "work");
        let now = drawn();
        assert!(now.contains("\"Toast\"") && now.contains("Cleared the data of app.example.com.") && now.contains("success"), "{now}");
    }

    #[test]
    fn a_failed_clear_shows_the_error_in_a_toast_and_does_not_reload() {
        wings_plugin::host::testing::answer(|_, _| Err("WebKit didn't answer".into()));
        only(Some("https://a.com/"));
        clear_site("t1".into(), "https://a.com/".into());
        wings_plugin::host::testing::settle();
        assert!(shown(|tab| tab.commands.is_empty()));
        let now = drawn();
        assert!(now.contains("WebKit didn't answer") && now.contains("danger"), "{now}");
    }

    #[test]
    fn only_web_pages_have_a_site_named_as_the_address_bar_shows_it() {
        assert_eq!(site_name("http://Localhost:4300/a?b#c").as_deref(), Some("localhost:4300"));
        assert_eq!(site_name("https://me:pw@x.com/").as_deref(), Some("x.com"));
        for other in ["", "about:blank", "file:///a", "https:///a"] {
            assert_eq!(site_name(other), None, "{other}");
        }
    }

    #[test]
    fn a_new_tab_shows_the_start_page_until_an_address_is_sent_and_then_starts_the_view_there() {
        only(None);
        let drawn = wings_plugin::ui::export(view()).0.to_string();
        assert!(!drawn.contains("\"WebView\""), "{drawn}");
        with(|page| page.send_active("reload", None));
        assert!(shown(|tab| tab.blank && tab.commands.is_empty()), "nothing to reload yet");
        with(|page| page.send_active("load", Some("http://localhost:5173/")));
        let drawn = wings_plugin::ui::export(view()).0.to_string();
        assert!(drawn.contains("\"WebView\"") && drawn.contains("\"url\":\"http://localhost:5173/\""), "{drawn}");
        assert!(shown(|tab| tab.commands.is_empty()), "the view loads its start address itself");
    }

    #[test]
    fn each_command_gets_a_new_token_so_the_view_runs_it_again() {
        let mut page = Page::fresh(Some("https://a.com/"), None);
        page.send_active("reload", None);
        page.send_active("reload", None);
        page.send_active("load", Some("https://a.com"));
        assert_eq!(page.active().commands.last(), Some(&web_command("load", Some("https://a.com"), 3)));
        assert_eq!(page.active().commands.len(), 3, "the earlier two are still sent, so none is dropped before the view runs it");
        for _ in 0..20 {
            page.send_active("reload", None);
        }
        assert_eq!(page.active().commands.len(), crate::tabs::COMMANDS_KEPT);
    }

    #[test]
    fn an_agents_tab_nobody_uses_is_closed_after_the_limit_with_its_group_but_never_the_tab_shown_or_the_persons_own() {
        const HALF_HOUR: f64 = 30.0 * 60_000.0;
        let close_idle = || close_idle_after(30);
        busy();
        with(|page| page.tabs.activate("t2"));
        wings_plugin::host::testing::set_now(1000.0);
        assert_eq!(close_idle(), 0, "the first check starts the counts");
        // t2 is shown; t3 sits unused; t1 is the person's own.
        wings_plugin::host::testing::set_now(1000.0 + HALF_HOUR + 1.0);
        assert_eq!(close_idle(), 1);
        assert_eq!(with(|page| page.tabs.list.iter().map(|tab| tab.id.clone()).collect::<Vec<_>>()), ["t1", "t2", "t4"]);
        assert!(with(|page| page.tabs.group("ses-b").is_none() && page.tabs.group("ses-a").is_some()), "a group goes with its last tab");
        // The person looks away; the tab starts its count then, and is closed one limit later.
        with(|page| page.tabs.activate("t4"));
        wings_plugin::host::testing::set_now(2000.0 + HALF_HOUR);
        assert_eq!(close_idle(), 0);
        wings_plugin::host::testing::set_now(2000.0 + 2.0 * HALF_HOUR + 1.0);
        assert_eq!(close_idle(), 1);
        assert_eq!(with(|page| page.tabs.list.iter().map(|tab| tab.id.clone()).collect::<Vec<_>>()), ["t1", "t4"]);
    }

    #[test]
    fn never_closes_nothing_and_the_default_is_ten_minutes() {
        busy();
        with(|page| page.tabs.activate("t2"));
        wings_plugin::host::testing::set_now(1000.0);
        assert_eq!(close_idle_after(0), 0);
        wings_plugin::host::testing::set_now(1000.0 + 100.0 * 3_600_000.0);
        assert_eq!(close_idle_after(0), 0, "never closes anything, however long");
        assert_eq!(settings::idle_minutes(), 10);
        assert_eq!(close_idle(), 1, "the default limit closes the one nobody used");
    }

    #[test]
    fn the_idle_check_runs_once_a_minute_only_while_an_agent_has_a_tab() {
        only(Some("https://a.com/"));
        WATCHING.with(|watching| watching.set(false));
        watch_idle();
        assert!(!WATCHING.with(Cell::get), "no agent tab, no timer");
        let agent = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://b.com/")));
        wings_plugin::host::testing::set_now(0.0);
        watch_idle();
        watch_idle();
        wings_plugin::host::testing::settle();
        assert!(WATCHING.with(Cell::get));
        wings_plugin::host::testing::set_now(40.0 * 60_000.0);
        wings_plugin::host::testing::fire_timers();
        wings_plugin::host::testing::settle();
        // The first check started its count: nothing closed yet. The next, a limit later, closes it and the timer ends with it.
        assert!(with(|page| page.tabs.get(&agent).is_some()));
        wings_plugin::host::testing::set_now(80.0 * 60_000.0);
        wings_plugin::host::testing::fire_timers();
        wings_plugin::host::testing::settle();
        assert!(with(|page| page.tabs.get(&agent).is_none()));
        assert!(!WATCHING.with(Cell::get));
    }

    #[test]
    fn a_page_is_recorded_once_when_it_has_finished_without_an_error() {
        let mut page = Page::default();
        let loading = WebState { loading: true, ..loaded("https://a.com/", "") };
        assert_eq!(page.apply("t1", loading.clone()).record, None);
        assert_eq!(page.apply("t1", loaded("https://a.com/", "A")).record, Some(("https://a.com/".into(), "A".into())));
        assert_eq!(page.apply("t1", WebState { can_go_back: true, ..loaded("https://a.com/", "A") }).record, None, "the same page again");
        let failed = WebState { error: Some("offline".into()), ..loaded("https://b.com/", "B") };
        assert_eq!(page.apply("t1", failed).record, None);
    }

    #[test]
    fn the_tab_title_follows_the_page_title_and_is_cut_to_80_characters() {
        let mut page = Page::default();
        assert_eq!(page.apply("t1", loaded("https://a.com/", "A")).title, Some(Some("A".into())));
        assert_eq!(page.apply("t1", loaded("https://a.com/", "A")).title, None);
        assert_eq!(page.apply("t1", loaded("https://a.com/", &"x".repeat(100))).title, Some(Some("x".repeat(80))));
        assert_eq!(page.apply("t1", loaded("https://a.com/", "")).title, Some(None), "back to the view's own title");
    }

    #[test]
    fn the_wings_tab_is_named_after_the_tab_shown_and_a_background_tab_does_not_rename_it() {
        let mut page = Page::fresh(Some("https://a.com/"), None);
        page.apply("t1", loaded("https://a.com/", "Mine"));
        let agent = page.tabs.open(Some(("ses-a", "Fix login bug")), Some("https://b.com/"));
        assert_eq!(page.apply(&agent, loaded("https://b.com/", "Agent page")).title, None, "the person is not looking at it");
        assert_eq!(page.title_effect(), None);
        page.tabs.activate(&agent);
        assert_eq!(page.title_effect(), Some(Some("Agent page".into())), "choosing the tab names the Wings tab after it");
        let blank = page.tabs.open(None, None);
        assert_eq!(page.tabs.active, blank);
        assert_eq!(page.title_effect(), Some(None), "a blank tab has the view's own title");
    }

    #[test]
    fn going_to_another_address_ends_an_edit_and_asks_about_the_store_for_web_pages_only() {
        let mut page = Page::default();
        page.tabs.active_mut().typed = Some("half".into());
        page.tabs.active_mut().store = true;
        let effects = page.apply("t1", loaded("https://chromewebstore.google.com/detail/x/y", ""));
        assert_eq!((page.active().typed.clone(), page.active().store, effects.check_store), (None, false, Some("https://chromewebstore.google.com/detail/x/y".into())));
        assert_eq!(page.apply("t1", loaded("about:blank", "")).check_store, None);
        assert_eq!(page.apply("t1", loaded("about:blank", "")).check_store, None);
    }

    #[test]
    fn typing_is_kept_until_the_address_changes() {
        let mut page = Page::default();
        page.tabs.active_mut().typed = Some("half".into());
        page.apply("t1", WebState { loading: true, ..loaded("", "") });
        assert_eq!(page.active().typed.as_deref(), Some("half"));
    }

    /// The first button in `tree` read out as `label`.
    fn button_named<'a>(tree: &'a Value, label: &str) -> Option<&'a Value> {
        if tree["type"] == "Button" && tree["props"]["label"] == label {
            return Some(tree);
        }
        let children = tree.as_array().or_else(|| tree["children"].as_array())?;
        children.iter().find_map(|child| button_named(child, label))
    }

    /// Every node of `kind` in `tree`.
    fn all<'a>(tree: &'a Value, kind: &str, out: &mut Vec<&'a Value>) {
        if tree["type"] == kind {
            out.push(tree);
        }
        for child in tree.as_array().or_else(|| tree["children"].as_array()).into_iter().flatten() {
            all(child, kind, out);
        }
    }

    fn views(tree: &Value) -> Vec<&Value> {
        let mut found = Vec::new();
        all(tree, "WebView", &mut found);
        found
    }

    /// The button whose text is `words`: `ui::button` puts its label in a text child.
    fn button_saying<'a>(tree: &'a Value, words: &str) -> Option<&'a Value> {
        if tree["type"] == "Button" && tree["children"].as_array().is_some_and(|kids| kids.iter().any(|kid| kid["text"] == words)) {
            return Some(tree);
        }
        let children = tree.as_array().or_else(|| tree["children"].as_array())?;
        children.iter().find_map(|child| button_saying(child, words))
    }

    fn last_command() -> Option<Value> {
        shown(|tab| tab.commands.last().cloned())
    }

    #[test]
    fn the_page_takes_the_browser_keys_and_each_does_what_a_browser_does() {
        only(Some("https://a.com/"));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let page = &tree[0]["props"];
        assert_eq!(page["shortcuts"], serde_json::json!(SHORTCUTS), "the page names its keys");
        assert_eq!(page["keepsPageKeys"], serde_json::json!(PAGE_KEYS), "and those that leave the keyboard in the web page");
        assert!(PAGE_KEYS.iter().all(|key| SHORTCUTS.contains(key)) && !PAGE_KEYS.contains(&"cmd-l") && !PAGE_KEYS.contains(&"cmd-f"));
        let take = |key: &str| assert!(handlers.call(page["onShortcut"].as_str().unwrap(), &serde_json::json!({ "key": key })));
        take("cmd-r");
        assert_eq!(last_command().unwrap()["action"], "reload");
        take("cmd-[");
        assert_eq!(last_command().unwrap()["action"], "back");
        take("cmd-]");
        assert_eq!(last_command().unwrap()["action"], "forward");
        // Cmd-T is a browser tab with the address field asked for the keyboard, not a terminal.
        take("cmd-t");
        assert_eq!(with(|page| (page.tabs.list.len(), page.active().blank, page.active().address_focus)), (2, true, 1));
        assert!(drawn().contains("\"autoFocus\":true"), "the address field asks for the keyboard");
        // Cmd-W closes the tab; Cmd-Shift-T brings it back at its address.
        take("cmd-w");
        assert_eq!(with(|page| page.tabs.list.len()), 1);
        take("cmd-t");
        with(|page| page.tabs.send("t3", "load", Some("https://b.com/")));
        take("cmd-w");
        take("cmd-shift-t");
        assert_eq!(shown(|tab| tab.url().to_owned()), "https://b.com/");
        take("cmd-l");
        assert_eq!(shown(|tab| tab.address_focus), 1);
        // Its address is selected as it takes the keyboard, so what is typed replaces it.
        assert!(drawn().contains("\"selectOnFocus\":true"), "the address field selects its text");
    }

    #[test]
    fn cmd_w_closes_the_browser_tab_and_only_the_last_one_asks_for_the_wings_tab_to_close() {
        only(Some("https://a.com/"));
        new_tab();
        shortcut("cmd-w");
        assert_eq!(with(|page| page.tabs.list.len()), 1, "one of two tabs closes and the Wings tab stays");
        let asked = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = asked.clone();
        host::testing::answer(move |method, _| {
            seen.borrow_mut().push(method.to_owned());
            Ok(Value::Null)
        });
        shortcut("cmd-w");
        assert_eq!(*asked.borrow(), ["closeTab"], "the last tab closes the Wings tab");
    }

    #[test]
    fn closing_every_tab_closes_the_page_with_all_of_its_tabs_at_once() {
        only(Some("https://a.com/"));
        new_tab();
        let asked = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = asked.clone();
        host::testing::answer(move |method, _| {
            seen.borrow_mut().push(method.to_owned());
            Ok(Value::Null)
        });
        close_page();
        assert_eq!(*asked.borrow(), ["closeTab"]);
    }

    #[test]
    fn cmd_f_opens_a_find_bar_that_searches_steps_counts_and_closes() {
        only(Some("https://a.com/"));
        shortcut("cmd-f");
        assert_eq!(shown(|tab| tab.find.clone()), Some(String::new()));
        assert!(drawn().contains("Find in page"));
        find_typed("cat".into());
        assert_eq!(last_command().unwrap(), wings_plugin::ui::web_find("cat", true, false, 1));
        with(|page| page.tabs.active_mut().state.find = Some(WebFind { matches: Some(5), current: 2, found: true }));
        assert!(drawn().contains("2 of 5"));
        shortcut("cmd-g");
        assert_eq!(last_command().unwrap(), wings_plugin::ui::web_find("cat", true, true, 2));
        shortcut("cmd-shift-g");
        assert_eq!(last_command().unwrap(), wings_plugin::ui::web_find("cat", false, true, 3));
        close_find();
        assert_eq!(last_command().unwrap()["action"], "stopFind");
        assert_eq!(shown(|tab| tab.find.clone()), None);
        assert!(!drawn().contains("Find in page"));
        // A blank tab has nothing to search.
        new_tab();
        shortcut("cmd-f");
        assert_eq!(shown(|tab| tab.find.clone()), None);
    }

    /// The text size keys zoom the page from wherever the keyboard is in it, the web page too, as `onTextScale` doesn't hear
    /// them there; Cmd-+, - and 0 are left to Wings, which zooms the whole window.
    #[test]
    fn the_zoom_keys_zoom_the_page() {
        only(Some("https://a.com/"));
        for (key, step) in [("cmd-alt-=", "in"), ("cmd-alt-shift-=", "in"), ("cmd-alt--", "out"), ("cmd-alt-0", "reset")] {
            shortcut(key);
            assert_eq!(last_command().unwrap()["do"], step, "{key}");
        }
        assert!(!["cmd-=", "cmd-shift-=", "cmd--", "cmd-0"].iter().any(|key| SHORTCUTS.contains(key)), "the window's zoom keys");
    }

    #[test]
    fn the_find_bar_says_n_of_m_found_or_no_matches() {
        let found = |matches, current, found| Some(WebFind { matches, current, found });
        assert_eq!(find_label("cat", found(Some(5), 2, true)), "2 of 5");
        assert_eq!(find_label("cat", found(Some(0), 0, false)), "No matches");
        assert_eq!(find_label("cat", found(None, 0, true)), "Found", "an engine that can't count");
        assert_eq!(find_label("cat", found(None, 0, false)), "No matches");
        assert_eq!(find_label("", found(Some(5), 2, true)), "", "nothing typed");
        assert_eq!(find_label("cat", None), "", "no answer yet");
    }

    #[test]
    fn the_font_keys_zoom_the_page_and_a_zoomed_page_shows_its_level_with_a_reset() {
        only(Some("https://a.com/"));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let scale = |step: &str| assert!(handlers.call(tree[0]["props"]["onTextScale"].as_str().unwrap(), &serde_json::json!({ "step": step })));
        for (step, wanted) in [("bigger", "in"), ("smaller", "out"), ("reset", "reset")] {
            scale(step);
            assert_eq!(last_command().unwrap()["do"], wanted, "{step}");
        }
        assert!(button_named(&wings_plugin::ui::export(view()).0, "110%").is_none(), "no level at 100%");
        with(|page| page.tabs.active_mut().state.zoom = 110);
        let (tree, handlers) = wings_plugin::ui::export(view());
        let level = button_named(&tree, "110%").expect("the level");
        assert!(handlers.call(level["props"]["onClick"].as_str().unwrap(), &Value::Null));
        assert_eq!(last_command().unwrap()["do"], "reset");
    }

    #[test]
    fn a_certificate_the_engine_refused_is_a_notice_with_go_back_and_proceed_that_send_the_persons_choice() {
        only(Some("https://localhost:8443/"));
        with(|page| {
            let tab = page.tabs.active_mut();
            tab.state.error = Some("The site's certificate isn't valid".into());
            tab.state.certificate = Some(("localhost:8443".into(), "self-signed".into()));
            tab.state.can_go_back = true;
        });
        let (tree, handlers) = wings_plugin::ui::export(view());
        let shown_text = tree.to_string();
        assert!(shown_text.contains("localhost:8443") && shown_text.contains("self-signed"), "{shown_text}");
        assert!(!shown_text.contains("The site's certificate isn't valid"), "the notice replaces the error line");
        let proceed = button_saying(&tree, "Proceed to localhost:8443 (unsafe)").expect("proceed names the site");
        assert!(handlers.call(proceed["props"]["onClick"].as_str().unwrap(), &Value::Null));
        assert_eq!(last_command().unwrap(), wings_plugin::ui::web_certificate(true, 1));
        let back = button_saying(&tree, "Go back").expect("go back");
        assert!(handlers.call(back["props"]["onClick"].as_str().unwrap(), &Value::Null));
        let sent = shown(|tab| tab.commands.iter().map(|command| command["action"].as_str().unwrap_or_default().to_owned()).collect::<Vec<_>>());
        assert_eq!(&sent[sent.len() - 2..], ["certificate", "back"], "giving up goes back to where there was a page");
        // Nothing but the notice's buttons sends it: no shortcut or other control does.
        assert!(!SHORTCUTS.iter().any(|key| { shortcut(key); last_command().is_some_and(|c| c["action"] == "certificate" && c["proceed"] == true && c["token"].as_u64() > Some(3)) }));
    }

    #[test]
    fn a_password_sheet_waiting_says_so_and_inspect_is_in_the_more_menu_for_chromium_only() {
        only(Some("https://intranet.test/"));
        with(|page| page.tabs.active_mut().state.auth = Some("intranet.test".into()));
        assert!(drawn().contains("intranet.test asks for a name and a password"));
        with(|page| page.tabs.active_mut().state = WebState { engine: "chromium".into(), ..loaded("https://a.com/", "") });
        let now = drawn();
        assert!(now.contains("Inspect") && now.contains("Clear data for a.com"), "{now}");
        let (tree, handlers) = wings_plugin::ui::export(view());
        let mut items = Vec::new();
        all(&tree, "Button", &mut items);
        let item = items.into_iter().find(|item| item["children"].to_string().contains("Inspect")).expect("the item");
        assert!(handlers.call(item["props"]["onClick"].as_str().unwrap(), &Value::Null));
        assert_eq!(last_command().unwrap()["action"], "inspect");
        with(|page| page.tabs.active_mut().state.engine = "webkit".into());
        assert!(!drawn().contains("Inspect"), "WebKit's inspector is Safari's");
    }

    /// claude.ai kept asking whether you're human in WebKit, and nothing said why.
    #[test]
    fn claude_ai_in_webkit_offers_chromium_and_its_settings_when_it_isnt_downloaded() {
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = asked.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params["kind"].clone()));
            if method == "webEngine" { Err("Chromium isn't downloaded".into()) } else { Ok(Value::Null) }
        });
        only(Some("https://claude.ai/login"));
        let on = |engine: &str, url: &str| {
            with(|page| page.tabs.active_mut().state = WebState { engine: engine.into(), ..loaded(url, "") });
            drawn().contains("Use Chromium")
        };
        assert!(!on("chromium", "https://claude.ai/login") && !on("webkit", "https://example.com/") && on("webkit", "https://claude.ai/login"));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let switch = button_saying(&tree, "Use Chromium").unwrap()["props"]["onClick"].as_str().unwrap().to_owned();
        asked.borrow_mut().clear();
        assert!(handlers.call(&switch, &Value::Null));
        wings_plugin::host::testing::settle();
        let methods: Vec<String> = asked.borrow().iter().map(|(method, _)| method.clone()).collect();
        assert_eq!(methods, ["webEngine", "openSettings"]);
    }

    #[test]
    fn the_toolbar_has_a_button_for_each_extension_with_its_icon_and_badge_and_a_click_names_it() {
        let extension = |id: &str, name: &str, icon: Option<&str>, badge: &str, enabled: bool| ExtensionButton {
            id: id.into(), name: name.into(), label: name.into(), icon: icon.map(str::to_owned), badge: badge.into(), enabled,
        };
        let state = WebState {
            extensions: vec![extension("e1", "Bitwarden", Some("ext-btn-1"), "3", true), extension("e2", "React Developer Tools", None, "", false)],
            ..loaded("https://github.com/", "GitHub")
        };
        only(Some("https://github.com/"));
        with(|page| page.tabs.active_mut().state = state);
        let (tree, handlers) = wings_plugin::ui::export(view());
        let bitwarden = button_named(&tree, "Bitwarden").expect("Bitwarden's button");
        assert_eq!((bitwarden["props"]["title"].as_str(), bitwarden["props"]["size"].as_str()), (Some("Bitwarden"), Some("sm")));
        let drawn = bitwarden.to_string();
        assert!(drawn.contains(r#""src":"ext-btn-1""#) && drawn.contains(r#""type":"Badge""#) && drawn.contains(r#""text":"3""#), "{drawn}");
        // No picture: the first letter of its name. Off: greyed.
        let react = button_named(&tree, "React Developer Tools").expect("React's button");
        assert_eq!((react["props"]["size"].as_str(), react["props"]["disabled"].as_bool()), (Some("icon-sm"), Some(true)));
        assert!(react.to_string().contains(r#""text":"R""#), "{react}");
        // A click sends the command that names it, which the view runs once.
        assert!(handlers.call(bitwarden["props"]["onClick"].as_str().unwrap(), &Value::Null));
        let sent = shown(|tab| (tab.commands.last().cloned(), tab.opening));
        assert_eq!(sent, (Some(web_extension_action("e1", 1)), Some(1)));
        // Wings refuses one that came without your click: the page says why.
        result_event("t1", &serde_json::json!({ "token": 1, "error": "only right after you click" }));
        assert_eq!(with(|page| page.problem.clone()), Some("only right after you click".into()));
        // A page with no extensions has no buttons for them.
        with(|page| page.tabs.active_mut().state.extensions.clear());
        assert!(button_named(&wings_plugin::ui::export(view()).0, "Bitwarden").is_none());
    }

    #[test]
    fn a_refused_extension_click_is_the_page_of_the_tab_that_sent_it() {
        only(Some("https://a.com/"));
        let other = with(|page| page.tabs.open(Some(("ses-a", "Agent")), Some("https://b.com/")));
        // The click came from the person's tab (t1); the same token from the agent's tab is the agent's, not a red line.
        with(|page| page.tabs.active_mut().opening = page.tabs.run("t1", |token| web_extension_action("e1", token)));
        result_event(&other, &serde_json::json!({ "token": 1, "error": "no" }));
        assert_eq!(with(|page| page.problem.clone()), None);
        result_event("t1", &serde_json::json!({ "token": 1, "error": "no" }));
        assert_eq!(with(|page| page.problem.clone()), Some("no".into()));
    }

    /// The handler `name` of the web view of tab `tab` in what is drawn now, and the handlers to call it with.
    fn view_handler(tab: &str, name: &str) -> (String, wings_plugin::ui::Handlers) {
        let (tree, handlers) = wings_plugin::ui::export(view());
        let found = views(&tree).into_iter().find(|view| view["props"]["name"] == format!("tab-{tab}")).unwrap_or_else(|| panic!("no view of {tab}: {tree}"));
        (found["props"][name].as_str().unwrap_or_else(|| panic!("no {name}")).to_owned(), handlers)
    }

    /// A window a page opens with your click is a tab beside it showing the view Wings made for it, which keeps its opener;
    /// its `window.close()` closes the tab.
    #[test]
    fn a_window_the_page_opens_is_a_tab_beside_it_on_the_view_wings_made_and_closing_itself_closes_it() {
        only(Some("https://app.example/"));
        with(|page| page.tabs.open(None, Some("https://other.example/")));
        with(|page| page.tabs.activate("t1"));
        let (on_popup, handlers) = view_handler("t1", "onPopup");
        assert!(handlers.call(&on_popup, &json!({ "url": "https://login.example/authorize", "background": false, "popup": 3 })));
        assert_eq!(with(|page| (page.tabs.order(), page.tabs.active.clone())), (vec!["t1".to_owned(), "t3".into(), "t2".into()], "t3".to_owned()));
        let tree = wings_plugin::ui::export(view()).0;
        let popup = views(&tree).into_iter().find(|view| view["props"]["name"] == "tab-t3").cloned().expect("the window's view");
        assert_eq!((popup["props"]["popup"].as_u64(), popup["props"]["url"].as_str()), (Some(3), Some("https://login.example/authorize")));
        assert!(popup["props"].get("hidden").is_none(), "it shows");
        let (on_close, handlers) = view_handler("t3", "onClose");
        assert!(handlers.call(&on_close, &Value::Null));
        assert_eq!(with(|page| (page.tabs.order(), page.tabs.active.clone())), (vec!["t1".to_owned(), "t2".into()], "t1".to_owned()), "it closed itself, back to its opener");
        // A Cmd-click opens a plain tab behind.
        let (on_popup, handlers) = view_handler("t1", "onPopup");
        assert!(handlers.call(&on_popup, &json!({ "url": "https://docs.example/", "background": true, "popup": null })));
        assert_eq!(with(|page| (page.tabs.active.clone(), page.tabs.get("t4").map(|tab| (tab.popup, tab.start.clone())))), ("t1".into(), Some((None, "https://docs.example/".into()))));
    }

    /// A window a page opens by itself isn't opened: the person sees a toast while they look at that page, and nothing else
    /// changes.
    #[test]
    fn a_window_opened_without_a_click_is_blocked_with_a_toast() {
        only(Some("https://app.example/"));
        let (on_popup, handlers) = view_handler("t1", "onPopup");
        assert!(handlers.call(&on_popup, &json!({ "url": "https://ads.example/", "blocked": true })));
        assert_eq!(with(|page| page.tabs.list.len()), 1);
        let now = drawn();
        assert!(now.contains("\"Toast\"") && now.contains("Blocked a pop-up from app.example that opened without a click."), "{now}");
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().blocked.clone()), Some("https://ads.example/".into()));
        // The next page it goes to starts with none.
        state("t1", loaded("https://app.example/next", "Next"));
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().blocked.clone()), None);
    }

    /// With the tab that downloaded a file closed, Show in Finder goes through a tab of the same profile, as Wings finds a
    /// download only among its view's profile's: through your own tab it said there was no such download.
    #[test]
    fn a_download_whose_tab_closed_is_shown_through_a_tab_of_its_profile() {
        only(Some("https://mine.example/"));
        let work = Some(Profile { partition: "work".into(), account: Some("work".into()) });
        let (from, other) = with(|page| {
            let from = page.tabs.open_with(None, Some("https://app.example/"), work.clone());
            let other = page.tabs.open_with(None, Some("https://app.example/other"), work.clone());
            page.downloads.heard(&from, None, false, work.clone(), WebDownload { id: 7, state: "done".into(), name: "roles.html".into(), ..WebDownload::default() });
            page.tabs.close(&from);
            (from, other)
        });
        act_on_download(&from, 7, "reveal");
        let (mine, carried) = with(|page| (page.tabs.get("t1").and_then(|tab| tab.commands.last().cloned()), page.tabs.get(&other).and_then(|tab| tab.commands.last().cloned())));
        assert_eq!(carried.map(|command| command["do"].clone()), Some(json!("reveal")), "a tab of the download's profile carries it");
        assert!(mine.as_ref().is_none_or(|command| command["action"] != "download"), "your own tab doesn't: {mine:?}");
    }

    /// A download shows under the page with how far it is, and the toolbar has a button for the list; it is stopped, shown in
    /// Finder or opened by a command naming it, whose refusal shows in the red line.
    #[test]
    fn a_download_shows_under_the_page_and_is_stopped_shown_or_opened_by_its_id() {
        only(Some("https://app.example/"));
        let (on_download, handlers) = view_handler("t1", "onDownload");
        let event = |state: &str, received: u64| json!({ "id": 7, "url": "https://app.example/report.pdf", "name": "report.pdf", "path": "/Users/me/Downloads/report.pdf", "state": state, "received": received, "total": 2_600_000, "error": null });
        assert!(handlers.call(&on_download, &event("progress", 1_200_000)));
        let (tree, handlers) = wings_plugin::ui::export(view());
        let now = tree.to_string();
        for shown in ["report.pdf", "46% · 1.2 MB of 2.6 MB", "\"Meter\"", "Downloads · 1"] {
            assert!(now.contains(shown), "{shown} is not in {now}");
        }
        assert!(button_named(&tree, "Downloads, 1 under way").is_some(), "the toolbar's button counts it");
        let stop = button_named(&tree, "Stop downloading").expect("a stop button");
        assert!(handlers.call(stop["props"]["onClick"].as_str().unwrap(), &Value::Null));
        assert_eq!(shown(|tab| tab.commands.last().cloned()), Some(json!({ "action": "download", "do": "cancel", "id": 7, "token": 1 })));
        assert!(handlers.call(&on_download, &event("done", 2_600_000)));
        let (tree, handlers) = wings_plugin::ui::export(view());
        assert!(tree.to_string().contains("Done · 2.6 MB") && button_named(&tree, "Downloads").is_some());
        let reveal = button_named(&tree, "Show in Finder").expect("Show in Finder");
        assert!(handlers.call(reveal["props"]["onClick"].as_str().unwrap(), &Value::Null));
        assert_eq!(shown(|tab| tab.commands.last().cloned()), Some(json!({ "action": "download", "do": "reveal", "id": 7, "token": 2 })));
        result_event("t1", &json!({ "token": 2, "error": "The file isn't in Downloads any more" }));
        assert_eq!(with(|page| page.problem.clone()), Some("The file isn't in Downloads any more".into()));
        // Hidden, the list goes and the button stays.
        let hide = button_named(&tree, "Hide downloads").expect("a hide button");
        assert!(handlers.call(hide["props"]["onClick"].as_str().unwrap(), &Value::Null));
        let (tree, _) = wings_plugin::ui::export(view());
        assert!(!tree.to_string().contains("Done · 2.6 MB") && button_named(&tree, "Downloads").is_some());
    }

    /// In a chat's pane there is no toolbar, so a download there (a zip the person clicked in Claude's tab, or one the page
    /// refused to start by itself) opens the list and the address row has the button for it: it was done silently before.
    #[test]
    fn a_download_in_a_chats_pane_shows_in_the_list_and_the_address_row_has_its_button() {
        only(None);
        let tab = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://staging.acme.dev/cart")));
        with(|page| page.tabs.get_mut(&tab).unwrap().state = loaded("https://staging.acme.dev/cart", "Cart"));
        with(|page| page.tabs.activate(&tab));
        agent_page::set_opened_for_test("tab-7", "pane");
        let (on_download, handlers) = view_handler(&tab, "onDownload");
        let blocked = json!({ "id": 3, "url": "blob:https://staging.acme.dev/1", "name": "project.zip", "path": "", "state": "blocked", "received": 0, "total": null, "error": downloads_blocked() });
        assert!(handlers.call(&on_download, &blocked));
        let (tree, _) = wings_plugin::ui::export(view());
        let now = tree.to_string();
        assert!(now.contains("Downloads · 1") && now.contains("project.zip") && now.contains("Click on the page"), "the list shows why: {now}");
        assert!(button_named(&tree, "Downloads").is_some(), "the address row has the button: {now}");
        assert!(with(|page| page.downloads.open));
    }

    fn downloads_blocked() -> &'static str {
        "The page tried to download more files by itself. Click on the page, then start the download again."
    }

    /// An agent's tab downloading doesn't put the list in front of the person.
    #[test]
    fn an_agents_download_does_not_open_the_list() {
        only(Some("https://app.example/"));
        let agent = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://a.example/")));
        let (on_download, handlers) = view_handler(&agent, "onDownload");
        assert!(handlers.call(&on_download, &json!({ "id": 1, "url": "https://a.example/x.zip", "name": "x.zip", "path": "/Users/me/Downloads/x.zip", "state": "progress", "received": 1, "total": null })));
        assert!(with(|page| page.downloads.list.len() == 1 && !page.downloads.open));
        assert_eq!(with(|page| page.downloads.of("ses-a").len()), 1);
    }

    /// A download Wings hands to another view because its own is gone is kept only if the page heard of it from its own
    /// view first: it never lands in another tab's or agent's list. Whether its tab showed a site signed in with imported
    /// cookies is kept with it, so closing the tab doesn't show an agent its whole address.
    #[test]
    fn a_rerouted_download_is_kept_only_if_known_and_keeps_whether_its_tab_was_signed_in_with_imported_cookies() {
        only(Some("https://app.example/"));
        let agent = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://a.example/")));
        with(|page| page.tabs.get_mut(&agent).unwrap().state.imported = true);
        let event = |id: u64, state: &str| json!({ "id": id, "url": "https://a.example/private/report.pdf?token=1", "name": "report.pdf", "path": "/Users/me/Downloads/report.pdf", "state": state, "received": 1, "total": null });
        let (agents, handlers) = view_handler(&agent, "onDownload");
        assert!(handlers.call(&agents, &event(1, "progress")));
        let (persons, handlers) = view_handler("t1", "onDownload");
        let mut rerouted = event(2, "progress");
        rerouted["rerouted"] = json!(true);
        assert!(handlers.call(&persons, &rerouted));
        assert_eq!(with(|page| page.downloads.list.len()), 1, "an unknown one another view hands on is dropped");
        let mut later = event(1, "done");
        later["rerouted"] = json!(true);
        assert!(handlers.call(&persons, &later));
        assert!(with(|page| page.downloads.list[0].event.state == "done" && page.downloads.list[0].group.as_deref() == Some("ses-a")), "a known one goes on, still the agent's");
        assert!(with(|page| page.downloads.list[0].imported));
    }

    #[test]
    fn the_page_is_a_toolbar_over_a_web_view_that_fills_and_offers_the_store_button_only_on_a_store_page() {
        only(Some("https://duckduckgo.com/"));
        let drawn = wings_plugin::ui::export(view()).0.to_string();
        assert!(drawn.contains("\"WebView\"") && drawn.contains("\"fill\":true") && drawn.contains("\"url\":\"https://duckduckgo.com/\""), "{drawn}");
        assert!(!drawn.contains("Add to Wings"));
        with(|page| page.tabs.active_mut().store = true);
        assert!(wings_plugin::ui::export(view()).0.to_string().contains("Add to Wings"));
    }

    #[test]
    fn a_page_opened_for_a_chat_has_no_pop_out() {
        only(Some("https://a.com/"));
        let drawn = wings_plugin::ui::export(view()).0.to_string();
        assert!(drawn.contains("Pop out into a window") && drawn.contains("\"TabStrip\""), "{drawn}");
        agent_page::start(Some(&json!({ "url": "https://a.com/", "for": "tab-12" })));
        let drawn = wings_plugin::ui::export(view()).0.to_string();
        assert!(!drawn.contains("Pop out into a window") && !drawn.contains("Put back in a tab") && drawn.contains("\"TabStrip\""), "{drawn}");
    }

    /// The person's tab t1 at a.com, an agent's group "Fix login bug" with a tab at b.com, another agent's "Write docs" with one
    /// at c.com, and the person's blank tab t4 (shown).
    fn busy() {
        only(Some("https://a.com/"));
        with(|page| {
            page.tabs.open(Some(("ses-a", "Fix login bug")), Some("https://b.com/"));
            page.tabs.open(Some(("ses-b", "Write docs")), Some("https://c.com/"));
            page.tabs.open(None, None);
        });
    }

    #[test]
    fn every_tab_with_a_page_draws_its_own_view_hidden_unless_shown_and_live_for_an_agents_group() {
        busy();
        let tree = wings_plugin::ui::export(view()).0;
        let found = views(&tree);
        let names: Vec<_> = found.iter().map(|view| view["props"]["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["tab-t1", "tab-t2", "tab-t3"], "the blank tab t4 has no view: {tree}");
        let flags = |view: &Value| (view["props"]["hidden"].as_bool().unwrap_or(false), view["props"]["live"].as_bool().unwrap_or(false), view["props"]["fill"].as_bool());
        assert_eq!(found.iter().map(|view| flags(view)).collect::<Vec<_>>(), [(true, false, Some(true)), (true, true, Some(true)), (true, true, Some(true))]);
        // Showing an agent's tab draws that view and hides the rest, and its start page gives way.
        with(|page| page.tabs.activate("t2"));
        let tree = wings_plugin::ui::export(view()).0;
        assert_eq!(views(&tree).iter().map(|view| flags(view)).collect::<Vec<_>>(), [(true, false, Some(true)), (false, true, Some(true)), (true, true, Some(true))]);
        // A tab of the person's own shown is not hidden and not live.
        with(|page| page.tabs.activate("t1"));
        let tree = wings_plugin::ui::export(view()).0;
        assert_eq!(views(&tree).iter().map(|view| flags(view)).collect::<Vec<_>>(), [(false, false, Some(true)), (true, true, Some(true)), (true, true, Some(true))]);
    }

    #[test]
    fn a_tab_views_events_name_its_tab_so_a_background_tab_keeps_its_own_state() {
        busy();
        let (tree, handlers) = wings_plugin::ui::export(view());
        let found = views(&tree);
        let on_state = |at: usize| found[at]["props"]["onState"].as_str().unwrap().to_owned();
        assert!(handlers.call(&on_state(1), &json!({ "url": "https://b.com/next", "title": "B next", "loading": false })));
        assert_eq!(with(|page| page.tabs.get("t2").map(|tab| tab.state.url.clone())), Some("https://b.com/next".into()));
        assert_eq!(with(|page| page.tabs.get("t1").map(|tab| tab.state.url.clone())), Some("https://a.com/".into()), "the person's tab is as it was");
    }

    /// The tab strip drawn now, and its handlers.
    fn strip() -> (Value, wings_plugin::ui::Handlers) {
        let (tree, handlers) = wings_plugin::ui::export(view());
        let mut strips = Vec::new();
        all(&tree, "TabStrip", &mut strips);
        (strips.first().cloned().cloned().expect("a tab strip"), handlers)
    }

    /// What each item of the strip is, in order: a group's id, or a tab's id with whether it is the one shown.
    fn items(strip: &Value) -> Vec<String> {
        strip["children"].as_array().unwrap().iter().map(|item| match item["type"].as_str() {
            Some("TabGroup") => format!("group {}", item["props"]["id"].as_str().unwrap()),
            _ => format!("{}{}", item["props"]["id"].as_str().unwrap(), if item["props"]["active"] == true { " (shown)" } else { "" }),
        }).collect()
    }

    #[test]
    fn the_strip_has_each_group_with_its_name_and_tabs_then_the_persons_tabs() {
        busy();
        with(|page| page.tabs.get_mut("t1").unwrap().state.title = "A page with a rather long title indeed".into());
        let (drawn, _) = strip();
        assert_eq!(items(&drawn), ["group ses-a", "t2", "group ses-b", "t3", "t1", "t4 (shown)"]);
        let children = drawn["children"].as_array().unwrap();
        // Each group has its name and a tone of its own, and its tabs say whose they are; a tab with no title is named by
        // its address, and the strip cuts a long one itself.
        assert_eq!((children[0]["props"]["name"].as_str(), children[2]["props"]["name"].as_str()), (Some("Fix login bug"), Some("Write docs")));
        assert_ne!(children[0]["props"]["tone"], children[2]["props"]["tone"]);
        assert_eq!((children[1]["props"]["group"].as_str(), children[1]["props"]["title"].as_str()), (Some("ses-a"), Some("https://b.com/")));
        assert_eq!(children[4]["props"]["title"], "A page with a rather long title indeed");
        assert!(children[4]["props"].get("group").is_none());
    }

    #[test]
    fn a_click_on_a_groups_label_folds_it_and_another_unfolds_it() {
        busy();
        with(|page| page.tabs.open(Some(("ses-a", "Fix login bug")), Some("https://b.com/2")));
        let (drawn, handlers) = strip();
        let fold = drawn["props"]["onGroup"].as_str().unwrap().to_owned();
        assert!(handlers.call(&fold, &json!({ "id": "ses-a" })));
        let (drawn, _) = strip();
        let group = &drawn["children"][0]["props"];
        assert_eq!((group["collapsed"].as_bool(), group["count"].as_u64()), (Some(true), Some(2)));
        assert!(with(|page| page.tabs.group("ses-a").unwrap().collapsed));
        assert!(handlers.call(&fold, &json!({ "id": "ses-a" })));
        assert!(!with(|page| page.tabs.group("ses-a").unwrap().collapsed));
    }

    #[test]
    fn the_strip_makes_a_tab_picks_one_and_closes_one() {
        only(Some("https://a.com/"));
        let (drawn, handlers) = strip();
        let on = |name: &str| drawn["props"][name].as_str().unwrap().to_owned();
        assert!(handlers.call(&on("onNew"), &Value::Null));
        assert_eq!((with(|page| page.tabs.list.len()), shown(|tab| tab.blank)), (2, true), "New tab opens a blank tab and shows it");
        assert!(handlers.call(&on("onSelect"), &json!({ "id": "t1" })));
        assert_eq!(with(|page| page.tabs.active.clone()), "t1");
        // Closing the shown tab shows its neighbour, and closing the last one closes the Browser.
        assert!(handlers.call(&on("onClose"), &json!({ "id": "t1" })));
        assert_eq!(with(|page| (page.tabs.list.len(), page.tabs.active.clone())), (1, "t2".into()));
        let asked = std::rc::Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = asked.clone();
        host::testing::answer(move |method, _| {
            seen.borrow_mut().push(method.to_owned());
            Ok(Value::Null)
        });
        assert!(handlers.call(&on("onClose"), &json!({ "id": "t2" })));
        assert_eq!(*asked.borrow(), ["closeTab"]);
    }

    #[test]
    fn the_tabs_are_kept_with_the_wings_tab_and_come_back_with_their_groups_and_the_one_shown() {
        busy();
        with(|page| {
            page.tabs.groups[0].collapsed = true;
            page.tabs.activate("t3");
            page.restored = true;
        });
        let kept = with(Page::to_save).expect("something to keep");
        assert_eq!(with(Page::to_save), None, "nothing changed since");
        with(|page| *page = Page::fresh(Some("https://other.com/"), None));
        with(|page| assert!(page.tabs.restore(&kept)));
        assert_eq!(with(|page| page.tabs.snapshot()), kept);
        let (drawn, _) = strip();
        assert_eq!(items(&drawn), ["group ses-a", "t2", "group ses-b", "t3 (shown)", "t1", "t4"]);
        assert_eq!(drawn["children"][0]["props"]["collapsed"], true);
        // Nothing is kept before the saved tabs have been read, which would write over them.
        with(|page| *page = Page::default());
        assert_eq!(with(Page::to_save), None);
    }

    #[test]
    fn a_restored_page_opens_a_new_address_as_one_more_tab_in_its_group_but_not_the_one_it_opened_with_before() {
        let args = |url: &str, group: Option<(&str, &str)>| OpenArgs { url: Some(url.into()), group: group.map(|(key, name)| (key.to_owned(), name.to_owned())), profile: None, for_chat: false, artifact: None, once: false };
        let first = args("https://a.com/", None);
        let mut page = Page::fresh(first.url.as_deref(), None);
        page.tabs.args_seen = first.signature();
        page.tabs.open(Some(("ses-a", "Fix login bug")), Some("https://b.com/"));
        let kept = page.tabs.snapshot();
        // Launched again with the same arguments: no duplicate.
        let mut again = Page::fresh(first.url.as_deref(), None);
        assert!(again.tabs.restore(&kept));
        again.open_args(&first);
        assert_eq!(again.tabs.list.len(), 2);
        // Opened with an address for an agent: a tab in its group, which is made when it isn't there.
        again.open_args(&args("https://new.com/", Some(("ses-c", "Check CI"))));
        assert_eq!(again.tabs.list.len(), 3);
        let target = again.tabs.target("ses-c").unwrap();
        assert_eq!((again.tabs.get(&target).unwrap().start.as_str(), again.tabs.group("ses-c").map(|group| group.name.as_str())), ("https://new.com/", Some("Check CI")));
        // The saved tabs win over the address: the tab that was shown still is.
        assert_eq!(again.tabs.active, "t1");
    }

    /// A profile of a Claude account, as the caller of an agent's tool call tells it.
    fn profile(account: Option<&str>) -> Profile {
        Profile::of_account(account)
    }

    fn partition_of(tab: &str) -> Option<String> {
        let tree = wings_plugin::ui::export(view()).0;
        let found = views(&tree).into_iter().find(|view| view["props"]["name"] == format!("tab-{tab}"))?.clone();
        found["props"]["partition"].as_str().map(str::to_owned)
    }

    /// An agent whose caller says its Claude account has its tabs' views keep their cookies in a store of that account's name,
    /// whichever way the tab was made: by the agent's navigate, by the page's own args, or restored with the Wings tab.
    #[test]
    fn an_agents_tabs_use_its_accounts_partition() {
        only(Some("https://mine.example/"));
        let work = with(|page| page.tabs.open_with(Some(("ses-a", "A")), Some("https://a.example/"), Some(profile(Some("Work")))));
        let default = with(|page| page.tabs.open_with(Some(("ses-b", "B")), Some("https://b.example/"), Some(profile(None))));
        assert_eq!((partition_of(&work).as_deref(), partition_of(&default).as_deref()), (Some("work"), Some("default")));
        // The args a page is opened with carry it to its first tab.
        let args = OpenArgs::from(Some(&json!({ "url": "https://c.example/", "group": { "key": "ses-c", "name": "C", "profile": { "partition": "staging", "account": "staging" } } })));
        assert!(!args.for_chat, "opened by an agent's call, not for a chat");
        assert!(OpenArgs::from(Some(&json!({ "url": "https://c.example/", "for": "tab-6", "group": { "key": "ses-c", "name": "C" } }))).for_chat);
        let mut page = Page::fresh_with(args.url.as_deref(), args.group.as_ref().map(|(key, name)| (key.as_str(), name.as_str())), args.profile.clone());
        assert_eq!(page.tabs.active_tab().profile, Some(Profile { partition: "staging".into(), account: Some("staging".into()) }));
        // And it is kept with the saved tabs, so a restart doesn't move an agent's tab into the person's store.
        let saved = page.tabs.snapshot();
        let mut again = Page::fresh(None, None);
        assert!(again.tabs.restore(&saved));
        assert_eq!(again.tabs.active_tab().profile, page.tabs.active_tab().profile);
        page.tabs.close("t1");
        // An agent's navigate that opens its first tab gives it the caller's profile.
        let caller = json!({ "key": "ses-n", "name": "N", "profile": { "partition": "work", "account": "Work" } });
        let out = std::rc::Rc::new(RefCell::new(None));
        let slot = out.clone();
        spawn(async move { *slot.borrow_mut() = Some(agent_page::run(json!({ "op": "navigate", "url": "https://new.example/", "caller": caller })).await) });
        wings_plugin::host::testing::settle();
        let opened = with(|page| page.tabs.of("ses-n").first().map(|tab| tab.id.clone())).expect("a tab for the caller");
        assert_eq!(partition_of(&opened).as_deref(), Some("work"));
    }

    /// The person's own tabs, and an agent's whose caller names no account, keep the plugin's store.
    #[test]
    fn the_persons_tabs_keep_the_plugin_store() {
        only(Some("https://mine.example/"));
        let plain = with(|page| page.tabs.open(Some(("ses-a", "A")), Some("https://a.example/")));
        let other = with(|page| page.tabs.open(None, Some("https://other.example/")));
        for tab in ["t1", plain.as_str(), other.as_str()] {
            assert_eq!(partition_of(tab), None, "{tab}");
        }
    }

    /// A window an agent's page opens is its tab's too: it keeps the opener's store.
    #[test]
    fn a_popup_keeps_its_openers_partition() {
        only(Some("https://mine.example/"));
        let opener = with(|page| page.tabs.open_with(Some(("ses-a", "A")), Some("https://a.example/"), Some(profile(Some("Work")))));
        let popup = WebPopup { url: "https://login.example/".into(), popup: Some(9), background: false, blocked: false };
        popup_opened(&opener, popup);
        let opened = with(|page| page.tabs.list.iter().find(|tab| tab.opened_by.as_deref() == Some(opener.as_str())).map(|tab| tab.id.clone())).expect("the popup's tab");
        assert_eq!(partition_of(&opened).as_deref(), Some("work"));
        // A person's own tab's popup stays in the plugin's store.
        let popup = WebPopup { url: "https://login.example/".into(), popup: Some(10), background: false, blocked: false };
        popup_opened("t1", popup);
        let own = with(|page| page.tabs.list.iter().find(|tab| tab.opened_by.as_deref() == Some("t1")).map(|tab| tab.id.clone())).expect("the person's popup");
        assert_eq!(partition_of(&own), None);
    }

    /// In its chat's pane the page has its tabs, the address row with the profile, and under an agent's tab a foot. As a page of
    /// its own, or before Wings says, it has the toolbar.
    #[test]
    fn a_page_placed_in_a_pane_draws_the_address_row_and_footer_not_the_toolbar() {
        only(None);
        let tab = with(|page| page.tabs.open_with(Some(("ses-a", "A")), Some("https://staging.acme.dev/cart"), Some(profile(Some("work")))));
        with(|page| page.tabs.get_mut(&tab).unwrap().state = loaded("https://staging.acme.dev/cart", "Cart"));
        with(|page| page.tabs.activate(&tab));
        agent_page::set_opened_for_test("tab-7", "");
        let kinds = |tree: &Value| (all_of(tree, "Toolbar"), button_named(tree, "Reload").is_some(), tree.to_string().contains("Take over"));
        assert_eq!(kinds(&wings_plugin::ui::export(view()).0), (1, true, false), "no word from Wings: the toolbar");
        agent_page::set_opened_for_test("tab-7", "page");
        assert_eq!(kinds(&wings_plugin::ui::export(view()).0), (1, true, false), "a page of its own: the toolbar");
        agent_page::set_opened_for_test("tab-7", "pane");
        let (tree, handlers) = wings_plugin::ui::export(view());
        assert_eq!(kinds(&tree), (0, true, true), "in the pane: the address row and the foot");
        let shown = tree.to_string();
        for words in ["staging.acme.dev/cart", "Work profile", "Claude is on this page", "Work profile: the sign-ins you, the chat and Claude's tabs share on your Work account.", "TabStrip"] {
            assert!(shown.contains(words), "{words}: {shown}");
        }
        // Taking over changes the words and the button, and giving back changes them again.
        let take = button_saying(&tree, "Take over").expect("Take over")["props"]["onClick"].as_str().unwrap().to_owned();
        assert!(handlers.call(&take, &Value::Null));
        let (tree, handlers) = wings_plugin::ui::export(view());
        assert!(tree.to_string().contains("You're driving. Claude waits."));
        let give = button_saying(&tree, "Give back to Claude").expect("Give back")["props"]["onClick"].as_str().unwrap().to_owned();
        assert!(handlers.call(&give, &Value::Null));
        assert!(wings_plugin::ui::export(view()).0.to_string().contains("Claude is on this page"));
        // The person's own tab there has nobody else on it.
        with(|page| page.tabs.open(None, Some("https://mine.example/")));
        assert_eq!(kinds(&wings_plugin::ui::export(view()).0), (0, true, false));
    }

    /// In a chat's pane the address row has the extensions' buttons the toolbar has, so the person can open their password
    /// manager's popup to sign in for Claude; a click names the extension for the shown tab, as the toolbar's does.
    #[test]
    fn a_page_in_a_chats_pane_has_the_extensions_buttons_in_its_address_row() {
        only(None);
        let tab = with(|page| page.tabs.open_with(Some(("ses-a", "A")), Some("https://staging.acme.dev/sign-in"), Some(profile(Some("work")))));
        let vault = ExtensionButton { id: "e1".into(), name: "Bitwarden".into(), label: "Bitwarden".into(), icon: Some("ext-btn-1".into()), badge: String::new(), enabled: true };
        with(|page| page.tabs.get_mut(&tab).unwrap().state = WebState { extensions: vec![vault], ..loaded("https://staging.acme.dev/sign-in", "Sign in") });
        with(|page| page.tabs.activate(&tab));
        agent_page::set_opened_for_test("tab-7", "pane");
        let (tree, handlers) = wings_plugin::ui::export(view());
        assert_eq!(all_of(&tree, "Toolbar"), 0, "in the pane: no toolbar");
        let bitwarden = button_named(&tree, "Bitwarden").unwrap_or_else(|| panic!("no button in the address row: {tree}"));
        assert!(handlers.call(bitwarden["props"]["onClick"].as_str().unwrap(), &Value::Null));
        let (sent, opening) = shown(|tab| (tab.commands.last().cloned(), tab.opening));
        assert_eq!((sent, opening.is_some()), (opening.map(|token| web_extension_action("e1", token)), true));
    }

    /// Every link from a plugin opened a Browser page of its own, and a new tab in the chat's profile was in Main.
    #[test]
    fn a_page_opened_again_opens_the_address_as_a_tab_in_its_profile() {
        only(Some("https://mine.example/"));
        let again = |args: Value| with(|page| page.opened_again(OpenArgs::from(Some(&args))));
        let home = json!({ "url": "https://claude.ai/", "profile": { "partition": "work", "account": "Work" } });
        again(home.clone());
        assert!(with(|page| page.tabs.list.len()) == 1, "kept until the saved tabs are read");
        with(|page| {
            page.restored = true;
            std::mem::take(&mut page.waiting).into_iter().for_each(|args| page.opened_again(args));
        });
        let opened = with(|page| page.active_id());
        assert_eq!((partition_of(&opened).as_deref(), with(|page| page.tabs.list.len())), (Some("work"), 2));
        // The same address in the same profile comes forward, in another it is another tab.
        with(|page| page.tabs.activate("t1"));
        again(home);
        assert_eq!(with(|page| (page.active_id(), page.tabs.list.len())), (opened, 2));
        again(json!({ "url": "https://claude.ai/" }));
        assert_eq!((shown(|tab| tab.profile.clone()), with(|page| page.tabs.list.len())), (None, 3));
        // An empty tab takes the address, and a new tab the profile of the one shown.
        open_in_profile(Some(profile(None)));
        new_tab();
        assert_eq!(shown(|tab| (tab.blank, tab.profile.clone())), (true, Some(profile(None))));
        let tabs = with(|page| page.tabs.list.len());
        again(json!({ "url": "http://localhost:5173/" }));
        assert_eq!((shown(|tab| (tab.start.clone(), tab.profile.clone())), with(|page| page.tabs.list.len())), (("http://localhost:5173/".into(), None), tabs));
    }

    /// Claude Code's sign-in address works once and carries its sign-in: it stays out of the saved tabs, history and Reopen.
    #[test]
    fn an_address_that_works_once_is_never_kept() {
        only(None);
        let url = "https://claude.ai/oauth/authorize?code=true&state=xyz";
        with(|page| {
            page.restored = true;
            page.opened_again(OpenArgs::from(Some(&json!({ "url": url, "once": true, "profile": { "partition": "work", "account": "Work" } }))));
        });
        assert_eq!(shown(|tab| tab.url().to_owned()), url);
        let id = with(|page| page.active_id());
        assert_eq!(with(|page| page.apply(&id, loaded(url, "Authorize"))).record, None);
        assert!(!with(|page| page.tabs.snapshot()).to_string().contains("authorize"));
        close_tab(&id);
        assert_eq!(with(|page| page.tabs.closed.clone()), [("https://claude.ai/".to_owned(), Some(profile(Some("Work"))))]);
    }

    /// The profile's menu names Main and each account, and opens the page in the one picked.
    #[test]
    fn the_profile_menu_opens_the_page_in_another_profile() {
        only(Some("https://mine.example/"));
        let account = |name: Option<&str>, email: &str| AccountChoice { name: name.map(str::to_owned), email: Some(email.into()), signed_in: true, current: false, promotion: None };
        with(|page| page.accounts = vec![account(None, "you@example.com"), account(Some("work"), "you@work.example")]);
        let (tree, handlers) = wings_plugin::ui::export(view());
        let drawn = tree.to_string();
        for words in ["Main profile", "Open this page in", "Your own browsing", "Claude account you@work.example", "Manage profiles"] {
            assert!(drawn.contains(words), "{words}: {drawn}");
        }
        let work = button_saying(&tree, "Work").expect("Work")["props"]["onClick"].as_str().unwrap().to_owned();
        assert!(handlers.call(&work, &Value::Null));
        assert_eq!(shown(|tab| (tab.start.clone(), tab.profile.clone())), ("https://mine.example/".into(), Some(profile(Some("work")))));
        assert_eq!(with(|page| page.tabs.list.len()), 2, "the page stays open in the one it was in");
    }

    /// Claude's page moves between its chat's pane and a tab of its own from its own buttons: Own tab in the pane's address row;
    /// as a tab of its own, a chip naming the chat (with its spinner while Claude works) that goes to it, and Back beside the
    /// chat. With its chat closed Wings names no chat, and neither shows.
    #[test]
    fn claudes_page_moves_to_its_own_tab_and_leads_back_to_its_chat() {
        only(None);
        let tab = with(|page| page.tabs.open_with(Some(("ses-a", "A")), Some("http://localhost:5173/orders"), None));
        with(|page| page.tabs.get_mut(&tab).unwrap().state = loaded("http://localhost:5173/orders", "Orders"));
        with(|page| page.tabs.activate(&tab));
        let asked = std::rc::Rc::new(RefCell::new(Vec::<(String, Value)>::new()));
        let seen = asked.clone();
        host::testing::answer(move |method, params| {
            seen.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        let click = |tree: &Value, handlers: &wings_plugin::ui::Handlers, name: &str| {
            let button = button_named(tree, name).unwrap_or_else(|| panic!("no {name}: {tree}"));
            assert!(handlers.call(button["props"]["onClick"].as_str().unwrap(), &Value::Null));
        };
        agent_page::set_opened_for_test("tab-7", "pane");
        let (tree, handlers) = wings_plugin::ui::export(view());
        click(&tree, &handlers, "Expand to a full tab");
        click(&tree, &handlers, "Close");
        agent_page::set_opened_for_test("tab-7", "page");
        agent_page::set_opener_for_test(json!({ "title": "Fix the orders table", "state": "working" }));
        let (tree, handlers) = wings_plugin::ui::export(view());
        assert!(button_named(&tree, "Expand to a full tab").is_none(), "a tab of its own already");
        let chip = button_named(&tree, "Go to Fix the orders table").unwrap_or_else(|| panic!("no chip: {tree}"));
        assert_eq!(all_of(chip, "Spinner"), 1, "the chat works: {chip}");
        click(&tree, &handlers, "Go to Fix the orders table");
        click(&tree, &handlers, "Back beside the chat");
        let calls: Vec<Value> = asked.borrow().iter().filter(|(method, _)| method == "placeTab").map(|(_, params)| params.clone()).collect();
        assert_eq!(calls, [json!({ "to": "own" }), json!({ "to": "away" }), json!({ "to": "opener" }), json!({ "to": "beside" })]);
        agent_page::set_opener_for_test(json!({ "title": "Fix the orders table", "state": "idle" }));
        assert_eq!(all_of(&wings_plugin::ui::export(view()).0, "Spinner"), 0, "no spinner while the chat rests");
        agent_page::set_opener_for_test(Value::Null);
        let shown = wings_plugin::ui::export(view()).0;
        assert!(button_named(&shown, "Go to Fix the orders table").is_none() && button_named(&shown, "Back beside the chat").is_none(), "its chat closed: {shown}");
    }

    fn all_of(tree: &Value, kind: &str) -> usize {
        let mut found = Vec::new();
        all(tree, kind, &mut found);
        found.len()
    }

    /// The "Give to" and "Take back" items of the Browser's More menu, as drawn, by their words.
    fn lending_words() -> Vec<String> {
        let (tree, _) = wings_plugin::ui::export(view());
        let mut items = Vec::new();
        all(&tree, "Button", &mut items);
        let words = items.into_iter().filter_map(|item| item["children"][0]["text"].as_str());
        words.filter(|words| words.starts_with("Give to") || words.starts_with("Take back")).map(str::to_owned).collect()
    }

    fn press_item(words: &str) {
        let (tree, handlers) = wings_plugin::ui::export(view());
        let mut items = Vec::new();
        all(&tree, "Button", &mut items);
        let item = items.into_iter().find(|item| item["children"].to_string().contains(words)).unwrap_or_else(|| panic!("no {words}"));
        assert!(handlers.call(item["props"]["onClick"].as_str().unwrap(), &Value::Null));
    }

    #[test]
    fn the_person_gives_their_tab_to_an_agent_group_from_the_more_menu_and_takes_it_back() {
        busy();
        with(|page| page.tabs.activate("t1"));
        assert_eq!(lending_words(), ["Give to Fix login bug", "Give to Write docs"], "one item for each agent group of the page");
        press_item("Give to Write docs");
        let (group, borrowed, target) = with(|page| (page.tabs.get("t1").unwrap().group.clone(), page.tabs.get("t1").unwrap().borrowed, page.tabs.target("ses-b")));
        assert_eq!((group.as_deref(), borrowed, target.as_deref()), (Some("ses-b"), true, Some("t1")));
        assert_eq!(lending_words(), ["Take back from Write docs"]);
        press_item("Take back from Write docs");
        assert_eq!(with(|page| (page.tabs.get("t1").unwrap().group.clone(), page.tabs.get("t1").unwrap().borrowed)), (None, false));
        // An agent's own tab, a blank one and a page with no agent group offer nothing.
        with(|page| page.tabs.activate("t2"));
        assert!(lending_words().is_empty());
        only(Some("https://a.com/"));
        assert!(lending_words().is_empty());
    }

    #[test]
    fn a_tab_on_a_site_kept_from_agents_is_not_offered_to_one() {
        busy();
        with(|page| {
            page.tabs.activate("t1");
            page.tabs.active_mut().state.imported = true;
        });
        assert!(lending_words().is_empty());
    }

    #[test]
    fn the_idle_check_gives_a_borrowed_tab_back_where_it_closes_an_agents_own() {
        const HALF_HOUR: f64 = 30.0 * 60_000.0;
        busy();
        with(|page| {
            page.tabs.lend("t1", "ses-a", "Fix login bug");
            page.tabs.activate("t4");
        });
        wings_plugin::host::testing::set_now(1000.0);
        assert_eq!(close_idle_after(30), 0);
        wings_plugin::host::testing::set_now(1000.0 + HALF_HOUR + 1.0);
        assert_eq!(close_idle_after(30), 3, "t1 (borrowed), t2 and t3");
        let left: Vec<(String, Option<String>)> = with(|page| page.tabs.list.iter().map(|tab| (tab.id.clone(), tab.group.clone())).collect());
        assert_eq!(left, [("t1".to_owned(), None), ("t4".to_owned(), None)], "the person's tab is back, the agents' own are closed");
        assert_eq!(with(|page| page.tabs.get("t1").unwrap().url().to_owned()), "https://a.com/", "with its page");
    }
}

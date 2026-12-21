//! Installing, approving, turning on and off, updating and removing plugins, as the desktop's Plugins section and its
//! `wings plugin` CLI do (`apps/desktop/src-tauri/src/lib.rs`, `control.rs`): through `wings-plugins`' `Store`, which
//! writes `plugins.json` and the plugin folders exactly as the desktop does. Every check is the store's: a new plugin
//! starts off and unapproved, a file always asks again, and an update that asks for more access stops the plugin until
//! it is approved again. A change starts or stops the plugin's main and pages right away.

use crate::workspace::NotifyWorkspace;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};

use gpui::{Context, ExternalPaths, PathPromptOptions, Task, Window};
use wings_plugins::store::{
    self, Available, Grant, Linked, PluginView, SecretScope, Source, Store,
};

use crate::{installed, markdown, page::plugin::PluginHost, saved::SavedPluginTab};

use super::{Active, Workspace, settings::Section};

/// What the Plugins section is doing, kept by the window so a download that ends after Settings closed still lands.
#[derive(Default)]
pub(super) struct Manage {
    /// `link` or `file` while that install runs.
    pub(super) installing: Option<&'static str>,
    pub(super) error: Option<String>,
    /// A companion of an official plugin is downloading.
    companion_busy: bool,
    /// Plugins being turned on, updated or removed.
    pub(super) busy: HashSet<String>,
    pub(super) row_error: HashMap<String, String>,
    /// Plugins waiting for you to review their access; the dialog shows the first and steps through the rest.
    pub(super) reviews: Vec<PluginView>,
    /// The plugin whose Remove was pressed and waits for a second click.
    pub(super) removing: Option<String>,
    /// The plugin whose page is open, in place of the list.
    pub(super) selected: Option<String>,
    /// Which list the Plugins page shows.
    pub(super) tab: super::plugin_manage_ui::PluginsTab,
    pub(super) browsing_available: bool,
    /// The GitHub link field shows under the header, from Add plugin.
    pub(super) adding_link: bool,
    /// The open menu, and where each menu button was last drawn (`add`, or a plugin's id), for it to open under.
    pub(super) menu: Option<super::plugin_manage_ui::PluginMenu>,
    pub(super) menu_bounds: Rc<RefCell<HashMap<String, gpui::Bounds<gpui::Pixels>>>>,
    /// Newer versions the last check found, by plugin id.
    pub(super) updates: HashMap<String, String>,
    /// Newer versions the last check found that need a newer Wings than this one, by plugin id.
    pub(super) needs_wings: HashMap<String, NeedsWings>,
    /// The official catalogue from the most recent successful check.
    pub(super) available: Vec<Available>,
    /// Why the most recent check couldn't load the catalogue.
    pub(super) available_error: Option<String>,
    pub(super) checking: bool,
    /// A periodic check elapsed while the window was inactive.
    pub(super) check_due: bool,
    /// Version announcements are once per plugin/version for this workspace.
    pub(super) announced: HashSet<String>,
    /// One persistent notice each for installed updates and newly available plugins.
    pub(super) announcements: Vec<Announcement>,
    /// The tabs a plugin had open when an update asking for more access turned it off, by plugin id, with the project
    /// each was in, for when it is approved and runs again.
    closed_for_approval: HashMap<String, Vec<(PathBuf, SavedPluginTab)>>,
    plugin_timer: Option<Task<()>>,
    plugin_check: Option<Task<()>>,
    pub(super) update_source: Option<Arc<dyn UpdateSource>>,
    /// The review shown has been up long enough for Turn on to count, as the setup approval's Allow.
    pub(super) review_armed: bool,
    review_arm: Option<Task<()>>,
    /// The README the selected plugin's page shows, read once per installed version.
    readme: RefCell<Option<Readme>>,
}

struct Readme {
    id: String,
    version: String,
    blocks: Option<Rc<Vec<markdown::Block>>>,
}

/// The desktop's `README_MAX_BYTES`: a bigger README isn't shown.
const README_MAX_BYTES: u64 = 256 * 1024;

/// `README.md` (any case) from a plugin folder, if it's there, inside the folder and not over 256 KB, as the desktop's
/// `read_readme`.
fn read_readme(dir: &Path) -> Option<String> {
    use std::io::Read;
    let name = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case("readme.md"))
        })?
        .file_name();
    // A symlink out of the folder is refused.
    let path = wings_plugins::loading::resolve(dir, name.to_str()?)?;
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > README_MAX_BYTES {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(README_MAX_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// A dropped path the desktop installs: a `.wings-plugin` file, by its name.
fn is_package(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|path| path.ends_with(".wings-plugin"))
}

/// Whether a drag over the window carries a plugin package, for the drop highlight.
pub(super) fn carries_package(paths: &ExternalPaths) -> bool {
    paths.paths().iter().any(|path| is_package(path))
}

/// A plugin update this Wings is too old for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NeedsWings {
    pub(super) version: String,
    pub(super) wings: String,
}

impl NeedsWings {
    pub(super) fn words(&self) -> String {
        format!("{} needs Wings {}", self.version, self.wings)
    }
}

pub(super) trait UpdateSource: Send + Sync {
    fn latest(&self, repo: &str, folder: Option<&str>) -> Result<Option<store::Latest>, String>;
    fn available(&self) -> Result<Vec<Available>, String>;
    /// The package a GitHub link names, as an Install button downloads it.
    fn fetch(&self, link: &str) -> Result<(Vec<u8>, Source), String>;
}

struct GithubUpdates;

impl UpdateSource for GithubUpdates {
    fn latest(&self, repo: &str, folder: Option<&str>) -> Result<Option<store::Latest>, String> {
        store::latest_version(repo, folder)
    }

    fn available(&self) -> Result<Vec<Available>, String> {
        store::available()
    }

    fn fetch(&self, link: &str) -> Result<(Vec<u8>, Source), String> {
        store::fetch_github(link)
    }
}

#[derive(Clone)]
pub(super) struct Announcement {
    pub(super) title: String,
    pub(super) body: String,
    pub(super) review: Review,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Review {
    Installed(String),
    Available,
}

impl Review {
    pub(super) fn slot(&self) -> usize {
        match self {
            Self::Installed(_) => 0,
            Self::Available => 1,
        }
    }
}

impl Manage {
    fn announce(&mut self, notice: Announcement) {
        self.announcements
            .retain(|old| old.review.slot() != notice.review.slot());
        self.announcements.push(notice);
    }
}

/// How long a review shows before Turn on answers, so a click meant for one can't land on the next.
const REVIEW_ARM_AFTER: std::time::Duration = std::time::Duration::from_secs(1);
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(20);
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);

impl Workspace {
    /// Queues plugins for review, each once, as the desktop's `enqueue`. A review that comes on screen arms after its
    /// moment.
    pub(super) fn queue_reviews(
        &mut self,
        plugins: impl IntoIterator<Item = PluginView>,
        cx: &mut Context<Self>,
    ) {
        let shown = self
            .manage
            .reviews
            .first()
            .map(|view| view.manifest.id.clone());
        for plugin in plugins {
            if !self
                .manage
                .reviews
                .iter()
                .any(|queued| queued.manifest.id == plugin.manifest.id)
            {
                self.manage.reviews.push(plugin);
            }
        }
        if shown.is_none() && !self.manage.reviews.is_empty() {
            self.arm_review(cx);
            self.take_review_focus(cx);
        }
    }

    /// Turn on waits a moment each time the plugin shown changes.
    fn arm_review(&mut self, cx: &mut Context<Self>) {
        self.manage.review_armed = false;
        self.manage.review_arm = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REVIEW_ARM_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                this.manage.review_armed = true;
                cx.notify_workspace();
            });
        }));
    }

    /// The review shown is done: the next one, if any, arms after its moment.
    fn next_review(&mut self, cx: &mut Context<Self>) {
        let done = (!self.manage.reviews.is_empty()).then(|| self.manage.reviews.remove(0));
        if !self.manage.reviews.is_empty() {
            self.arm_review(cx);
        } else if let Some(done) = done {
            self.leave("review", done, crate::ui::motion::POPUP_IN, cx);
            self.give_back_review_focus(cx);
        }
        cx.notify_workspace();
    }

    /// Where the official list and its packages come from: GitHub, unless a test supplied a source.
    pub(super) fn updates_source(&self) -> Arc<dyn UpdateSource> {
        self.manage
            .update_source
            .clone()
            .unwrap_or_else(|| Arc::new(GithubUpdates))
    }

    fn store(&self) -> Result<Arc<Mutex<Store>>, String> {
        self.plugin_env
            .store
            .clone()
            .ok_or_else(|| "This Wings has no plugin folder".into())
    }

    /// The installed plugins, as the Plugins section lists them.
    pub(super) fn plugin_views(&self) -> Vec<PluginView> {
        self.plugin_env
            .store
            .as_ref()
            .map(|store| store.lock().unwrap().list())
            .unwrap_or_default()
    }

    /// Whether the plugin is on and approved, so the desktop runs it, and can't run here because it is built for
    /// JavaScript: its main isn't a `.wasm` and it has no module to run.
    pub(super) fn built_for_javascript(&self, view: &PluginView) -> bool {
        view.enabled
            && view.approved
            && !self.plugin_runs(&view.manifest.id)
            && !view.manifest.main.ends_with(".wasm")
    }

    /// Whether the plugin's main runs in this window.
    pub(super) fn plugin_runs(&self, id: &str) -> bool {
        self.plugins.iter().any(|installed| installed.id == id)
    }

    /// Installs a package, deletes what a plugin it replaced from somewhere else kept, and starts it again if it may run.
    pub(super) fn install_package(
        &mut self,
        bytes: &[u8],
        source: Source,
        expected_id: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PluginView, String> {
        let (view, dropped) = self
            .store()?
            .lock()
            .unwrap()
            .install(bytes, source, expected_id)?;
        if let Some(old) = dropped {
            self.forget_plugin_data(&view.manifest.id, &old);
        }
        self.restart_plugin(&view.manifest.id, window, cx);
        Ok(view)
    }

    /// Runs a plugin folder where it is, or reads one that's linked again, which restarts it.
    pub(super) fn link_plugin(
        &mut self,
        folder: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Linked, String> {
        let linked = self.store()?.lock().unwrap().link(folder)?;
        self.restart_plugin(&linked.view.manifest.id, window, cx);
        Ok(linked)
    }

    /// Turning a plugin on approves `shown`, the access the dialog showed, if it is still what the manifest asks for.
    pub(super) fn set_plugin_enabled(
        &mut self,
        id: &str,
        enabled: bool,
        shown: Option<Grant>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PluginView, String> {
        let view = self
            .store()?
            .lock()
            .unwrap()
            .set_enabled(id, enabled, shown)?;
        self.restart_plugin(id, window, cx);
        // Turning a plugin on turns on the companions the store approved with it.
        for companion in store::companions_of(id) {
            if self.plugin_runs(companion) != self.store()?.lock().unwrap().active(companion).is_some() {
                self.restart_plugin(companion, window, cx);
            }
        }
        Ok(view)
    }

    pub(super) fn remove_plugin(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let old = self.store()?.lock().unwrap().remove(id)?;
        if let Some(old) = old {
            self.forget_plugin_data(id, &old);
        }
        self.manage.updates.remove(id);
        self.manage.needs_wings.remove(id);
        self.restart_plugin(id, window, cx);
        Ok(())
    }

    /// Follows up on what the store did with plugins that have a new id (`Store::adopt_renamed`), once as the app starts.
    /// A renamed one's storage and keychain secrets are keyed by its id and scope, so they move to the new id. Its web
    /// data stays where it is, since `web::Profile` keeps naming it by its old id. The old copy of one that was installed
    /// under both ids is forgotten like a removed plugin.
    pub(super) fn adopt_renamed_plugins(&self, renamed: Vec<Result<store::Renamed, String>>) {
        for result in renamed {
            match result {
                Ok(store::Renamed::Moved { from, to, scope, secrets }) => {
                    if let Some(paths) = &self.config.plugins
                        && let Err(error) = wings_plugin_storage::Storage::new(paths.storage.clone()).rename(from, to, &scope)
                    {
                        eprintln!("[plugins] couldn't move {from} storage to {to}: {error}");
                    }
                    for name in secrets {
                        match crate::secrets::get(from, &scope, &name) {
                            Ok(Some(value)) => match crate::secrets::set(to, &scope, &name, &value) {
                                Ok(()) => {
                                    let _ = crate::secrets::delete(from, &scope, &name);
                                }
                                Err(error) => eprintln!("[plugins] couldn't move {from} secret {name} to {to}: {error}"),
                            },
                            Ok(None) => {}
                            Err(error) => eprintln!("[plugins] couldn't read {from} secret {name}: {error}"),
                        }
                    }
                }
                Ok(store::Renamed::Dropped { from, old }) => self.forget_plugin_data(from, &old),
                Err(error) => eprintln!("Couldn't rename a plugin: {error}"),
            }
        }
    }

    /// Deletes the secrets and storage of a scope nothing can reach any more. A failure only leaves an orphan.
    pub(super) fn forget_plugin_data(&self, id: &str, old: &SecretScope) {
        for name in &old.names {
            if let Err(error) = crate::secrets::delete(id, &old.scope, name) {
                eprintln!("[plugins] couldn't delete {id} secret {name}: {error}");
            }
        }
        if let Some(paths) = &self.config.plugins
            && let Err(error) =
                wings_plugin_storage::Storage::new(paths.storage.clone()).remove(id, &old.scope)
        {
            eprintln!("[plugins] couldn't delete {id} storage: {error}");
        }
        // Its web pages' data: its extensions and the list of sites signed in with imported cookies (Wings' folder), and
        // what WebKit keeps apart from it (cookies, site data, extensions' storage).
        if let Some(paths) = &self.config.plugins {
            let profile = crate::web::Profile::of(id, &old.scope, &paths.storage);
            // Each partition's own store goes too (`WebView`'s `partition`): its folder is under the web folder, which
            // goes below, but WebKit's store of it and Chromium's folder of it are found by the names listed here.
            #[cfg(target_os = "macos")]
            for partition in crate::web::partitions(&profile) {
                crate::web::mac::forget_profile(&profile.with_partition(&partition));
            }
            #[cfg(target_os = "macos")]
            crate::web::mac::forget_profile(&profile);
            #[cfg(target_os = "macos")]
            crate::web::chromium::runtime::remove_partition_folders(&profile);
            match std::fs::remove_dir_all(&profile.dir) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => eprintln!("[plugins] couldn't delete {id} web data: {error}"),
                _ => {}
            }
        }
    }

    /// Stops the plugin if it runs, then starts what the store says may run of it now, and tells Claude Code's sessions
    /// its tools may have changed. A plugin that runs on, updated or restarted, keeps its tabs, sidebars and windows
    /// where they are and loads its new code into them, and the programs they run go on into it. One that is turned off,
    /// removed, or waits for you to approve what it now asks for closes everything of its own.
    pub(super) fn restart_plugin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let settings_shown = self.settings_plugin() == Some(id);
        let settings_sub = self.settings_sub().map(str::to_owned);
        let found: Vec<_> = match (&self.config.plugins, &self.plugin_env.store) {
            (Some(_), Some(store)) => installed::discover_in(&store.lock().unwrap())
                .into_iter()
                .filter(|found| found.id == id)
                .collect(),
            _ => Vec::new(),
        };
        let old = self
            .plugins
            .iter()
            .find(|installed| installed.id == id)
            .map(|installed| installed.host.clone());
        let in_place = old.is_some() && !found.is_empty();
        if old.is_some() && found.is_empty() && self.waits_for_approval(id) {
            self.note_tabs_for_approval(id);
        }
        let handover = old.as_ref().filter(|_| in_place).map(|host| host.hand_over());
        let had_blocks = self.stop_plugin(id, in_place, window, cx);
        let started = match &self.config.plugins {
            Some(paths) if !found.is_empty() => {
                let env: Arc<dyn crate::page::plugin::Env> = self.plugin_env.clone();
                installed::start_with(found, paths, &env, handover)
            }
            _ => Vec::new(),
        };
        self.plugin_env.set_plugins(&started);
        let has_blocks = started
            .iter()
            .any(|installed| !installed.plugin.manifest.contributes.blocks.is_empty());
        self.plugins.extend(started);
        self.plugins
            .sort_by_key(|installed| installed.name.to_lowercase());
        self.find_chat();
        self.reopen_tabs_closed_for_approval(id, cx);
        if in_place {
            self.reload_plugin_pages(id, old.as_deref(), window, cx);
        }
        // The run before goes now, once none of its pages shows.
        drop(old);
        // Its settings page loads again, as the desktop's does when the plugin restarts.
        if settings_shown && let Some(section) = self.plugin_settings_page_at(id, settings_sub.as_deref(), cx) {
            self.set_settings_section(section, cx);
        }
        self.after_plugins_changed(had_blocks || has_blocks, cx);
    }

    /// Whether the plugin is installed but its access isn't approved, as after an update asked for more. One the user
    /// turned off, or removed, keeps its approval or has none to wait for, so its tabs don't come back.
    fn waits_for_approval(&self, id: &str) -> bool {
        self.plugin_env
            .store
            .as_ref()
            .and_then(|store| store.lock().unwrap().view(id))
            .is_some_and(|view| !view.approved)
    }

    /// Remembers the plugin's tabs, in the shown project and the parked ones, before they close, in the order they were.
    fn note_tabs_for_approval(&mut self, id: &str) {
        let noted: Vec<(PathBuf, SavedPluginTab)> = self
            .all_plugin_tabs()
            .filter(|(_, tab)| tab.plugin == id)
            .map(|(path, tab)| (path.to_path_buf(), tab.saved()))
            .collect();
        if !noted.is_empty() {
            self.manage.closed_for_approval.insert(id.to_owned(), noted);
        }
    }

    /// Opens the tabs `note_tabs_for_approval` kept, each in its project and place, now the plugin runs again. A tab whose
    /// view the new version no longer has is dropped, as at launch.
    fn reopen_tabs_closed_for_approval(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.plugins.iter().any(|installed| installed.id == id) {
            return;
        }
        let Some(noted) = self.manage.closed_for_approval.remove(id) else {
            return;
        };
        let shown = self.config.project.clone();
        let projects: Vec<PathBuf> = noted.iter().fold(Vec::new(), |mut seen, (path, _)| {
            if !seen.contains(path) {
                seen.push(path.clone());
            }
            seen
        });
        for path in projects {
            let tabs: Vec<SavedPluginTab> =
                noted.iter().filter(|(at, _)| *at == path).map(|(_, tab)| tab.clone()).collect();
            if path == shown {
                self.restore_plugin_tabs(&tabs, &path, cx);
            } else if self.parked.contains_key(&path) {
                // Opened aside, so the shown project's tabs stay as they are, then handed to the parked project.
                let kept = std::mem::take(&mut self.shown.plugin_tabs);
                self.restore_plugin_tabs(&tabs, &path, cx);
                let opened = std::mem::replace(&mut self.shown.plugin_tabs, kept);
                if let Some(parked) = self.parked.get_mut(&path) {
                    parked.tabs.plugin_tabs.extend(opened);
                }
            }
        }
        self.save(cx);
        cx.notify_workspace();
    }

    /// Closes everything of the plugin's that shows, in every project, but with `keep_pages` its tabs, sidebars and
    /// windows, which its next run loads into (`reload_plugin_pages`), and drops its main. Whether it had blocks.
    fn stop_plugin(&mut self, id: &str, keep_pages: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(at) = self.plugins.iter().position(|installed| installed.id == id) else {
            return false;
        };
        if !keep_pages {
            self.close_plugin_pages(id, window, cx);
        }
        // Settings shows Plugins instead of its page, as the desktop's does for a plugin that isn't on.
        if self.settings_plugin() == Some(id) {
            self.set_settings_section(Section::Plugins, cx);
        }
        if self
            .plugin_ui
            .diff
            .as_ref()
            .is_some_and(|(viewer, _)| viewer.read(cx).view.plugin_id == id)
        {
            self.close_diff_view(window, cx);
        }
        for shown in self.plugin_ui.badges.values_mut() {
            shown.remove(id);
        }
        self.plugin_ui.badges.retain(|_, shown| !shown.is_empty());
        for shown in self.plugin_ui.statuses.values_mut() {
            shown.remove(id);
        }
        self.plugin_ui.statuses.retain(|_, shown| !shown.is_empty());
        self.plugin_ui.labels.retain(|(plugin, _), _| plugin != id);
        self.plugin_ui.dock.forget(id);
        self.plugin_ui.popover.forget(id);
        if self
            .badge_card
            .as_ref()
            .is_some_and(|card| card.plugin == id)
        {
            self.badge_card = None;
        }
        self.sections.forget_plugin(id);
        self.plugin_env.running.remove(id);
        let stopped = self.plugins.remove(at);
        self.find_chat();
        !stopped.plugin.manifest.contributes.blocks.is_empty()
    }

    /// Closes the plugin's tabs in every project, its sidebars and its windows.
    fn close_plugin_pages(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        while let Some(index) = self.shown.plugin_tabs.iter().position(|tab| tab.plugin == id) {
            self.close_plugin_tab(index, window, cx);
        }
        // The shown project's are closed by now.
        let parked_tabs: Vec<usize> =
            self.all_plugin_tabs().filter(|(_, tab)| tab.plugin == id).map(|(_, tab)| tab.id).collect();
        for tab in parked_tabs {
            self.release_page_terminals(tab);
        }
        for parked in self.parked.values_mut() {
            let gone: Vec<usize> = parked
                .tabs
                .plugin_tabs
                .iter()
                .filter(|tab| tab.plugin == id)
                .map(|tab| tab.id)
                .collect();
            parked.tabs.plugin_tabs.retain(|tab| tab.plugin != id);
            if let Some(right) = &mut parked.right {
                right.remove_plugin(id);
            }
            if matches!(parked.tabs.active, Active::Plugin(tab) if gone.contains(&tab)) {
                parked.tabs.active = parked.tabs.first_terminal_or_issues();
            }
        }
        self.right.remove_plugin(id);
        self.sidebar_pages.retain(|(plugin, _), _| plugin != id);
        let windows: Vec<_> = self
            .plugin_ui
            .windows
            .keys()
            .filter(|(plugin, _)| plugin == id)
            .cloned()
            .collect();
        for key in windows {
            if let Some(handle) = self.plugin_ui.windows.remove(&key) {
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
    }

    /// Loads the plugin's new run into each of its pages that shows, where it shows, in place of the run `old`: a tab
    /// keeps its place, args and saved state, and its page finds the programs its page before left running. A page the
    /// plugin no longer has closes, and so does every one when it didn't start again.
    fn reload_plugin_pages(&mut self, id: &str, old: Option<&PluginHost>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(installed) = self.plugins.iter().find(|installed| installed.id == id) else {
            return self.close_plugin_pages(id, window, cx);
        };
        let host = installed.host.clone();
        let pages: HashMap<String, Arc<str>> =
            installed.pages.iter().map(|page| (page.id.clone(), page.source.clone())).collect();
        let sidebars: HashMap<String, Arc<str>> =
            installed.sidebars.iter().map(|page| (page.id.clone(), page.source.clone())).collect();
        let window_pages: HashMap<(String, String), String> = self
            .plugin_ui
            .windows
            .keys()
            .filter(|(plugin, _)| plugin == id)
            .filter_map(|key| Some((key.clone(), super::plugin_windows::window_view(installed, &key.1).ok()?.0)))
            .collect();
        let reload = |tab: &super::plugins::PluginTab, cx: &mut Context<Self>| {
            let Some(source) = pages.get(&tab.view) else {
                return false;
            };
            let opener = host.page(false, 0, tab.args.as_ref(), Some(tab.state.clone()), source);
            tab.page.update(cx, |page, cx| page.reload_from(opener, cx));
            true
        };
        let gone: Vec<usize> = self
            .all_plugin_tabs()
            .map(|(_, tab)| tab)
            .filter(|tab| tab.plugin == id && !reload(tab, cx))
            .map(|tab| tab.id)
            .collect();
        for tab in &gone {
            if let Some(index) = self.shown.plugin_tabs.iter().position(|open| open.id == *tab) {
                self.close_plugin_tab(index, window, cx);
            } else {
                self.release_page_terminals(*tab);
            }
        }
        let no_sidebar = |key: &(String, String)| key.0 == id && !sidebars.contains_key(&key.1);
        for parked in self.parked.values_mut() {
            parked.tabs.plugin_tabs.retain(|tab| !gone.contains(&tab.id));
            if let Some(right) = &mut parked.right {
                right.remove_where(no_sidebar);
            }
            if matches!(parked.tabs.active, Active::Plugin(tab) if gone.contains(&tab)) {
                parked.tabs.active = parked.tabs.first_terminal_or_issues();
            }
        }
        self.right.remove_where(no_sidebar);
        self.sidebar_pages.retain(|key, _| !no_sidebar(key));
        for (key, page) in self.sidebar_pages.iter().filter(|(key, _)| key.0 == id) {
            let opener = host.page(false, 0, None, None, &sidebars[&key.1]);
            page.update(cx, |page, cx| page.reload_from(opener, cx));
        }
        let windows: Vec<_> = self
            .plugin_ui
            .windows
            .iter()
            .filter(|((plugin, _), _)| plugin == id)
            .map(|(key, handle)| (key.clone(), *handle))
            .collect();
        for (key, handle) in windows {
            let reloaded = window_pages.get(&key).is_some_and(|source| {
                handle.update(cx, |view, window, cx| view.reload(&host, old, source, window, cx)).is_ok()
            });
            if !reloaded {
                self.plugin_ui.windows.remove(&key);
                let _ = handle.update(cx, |_, window, _| window.remove_window());
            }
        }
        self.sync_plugin_visibility(cx);
    }

    /// What every start or stop changes besides the plugin's own things: who reads transcripts, the project page's
    /// blocks, what the plugins were last told, and the tools Claude Code is offered.
    fn after_plugins_changed(&mut self, blocks: bool, cx: &mut Context<Self>) {
        let followed = !self.transcript_plugins.is_empty();
        self.transcript_plugins = self
            .plugins
            .iter()
            .filter(|installed| !installed.plugin.manifest.permissions.transcript.is_empty())
            .map(|installed| installed.plugin.clone())
            .collect();
        // The first plugin that reads transcripts needs the detection that follows them.
        if !followed
            && !self.transcript_plugins.is_empty()
            && let Some(dir) = self.config.agents.clone()
        {
            self._detection = Some(Self::detect(dir, true, cx));
        }
        if blocks {
            self.reload_project_pages(cx);
        }
        // Links in pages are those of the plugins that run now.
        self.refresh_links(cx);
        // A new main hears of the panes on the next frame.
        self.plugin_ui.signature = 0;
        self.plugin_env.clients.notify_changed();
        cx.notify_workspace();
    }

    // ---- What the Plugins section's buttons do ----

    /// Starts an install from the GitHub link typed in the Plugins section.
    pub(super) fn install_from_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self
            .settings
            .as_ref()
            .map(|dialog| dialog.link.read(cx).text.trim().to_owned())
            .filter(|link| !link.is_empty())
        else {
            return;
        };
        if self.manage.installing.is_some() {
            return;
        }
        let download = cx
            .background_executor()
            .spawn(async move { store::fetch_github(&link) });
        self.run_install("link", download, window, cx);
    }

    /// Installs an official catalogue entry through the same GitHub download and permission-review path as a pasted link.
    pub(super) fn install_available(
        &mut self,
        link: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.manage.installing.is_some() {
            return;
        }
        let source = self.updates_source();
        let download = cx
            .background_executor()
            .spawn(async move { source.fetch(&link) });
        self.run_install("available", download, window, cx);
    }

    /// Installs, one after another, the plugins an official plugin needs that aren't installed (the store's
    /// `missing_companions`), from the Wings repo like the catalogue's Install. The store approves one that asks for
    /// nothing its parent doesn't; one that asks for more, once its parent is approved, waits for the usual review. A
    /// failed download is only logged: the next check tries again.
    pub(super) fn install_missing_companions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.manage.companion_busy {
            return;
        }
        let Ok(store) = self.store() else {
            return;
        };
        let Some(link) = store.lock().unwrap().missing_companions().into_iter().next() else {
            return;
        };
        self.manage.companion_busy = true;
        let source = self.updates_source();
        let download = cx.background_executor().spawn({
            let link = link.clone();
            async move { source.fetch(&link) }
        });
        cx.spawn_in(window, async move |this, cx| {
            let package = download.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.manage.companion_busy = false;
                match package.and_then(|(bytes, source)| this.install_package(&bytes, source, None, window, cx)) {
                    Ok(view) => {
                        let parent = store::parent_of(&view.manifest.id).and_then(|parent| {
                            let store = this.store().ok()?;
                            let view = store.lock().unwrap().view(parent);
                            view
                        });
                        let parent_approved = parent.is_some_and(|parent| parent.approved);
                        if !view.approved && parent_approved {
                            this.queue_reviews([view], cx);
                        }
                        this.install_missing_companions(window, cx);
                    }
                    Err(error) => eprintln!("[plugins] couldn't install {link}: {error}"),
                }
                cx.notify_workspace();
            });
        })
        .detach();
    }

    /// Asks for a `.wings-plugin` file and installs it.
    pub(super) fn install_from_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.manage.installing.is_some() {
            return;
        }
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Install".into()),
        });
        let task = cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| this.install_file(path, window, cx));
        });
        task.detach();
    }

    /// Installs the `.wings-plugin` file at `path`, as dropping it on the desktop's window does.
    pub(super) fn install_file(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let read = cx
            .background_executor()
            .spawn(async move { store::read_package(&path).map(|bytes| (bytes, Source::File)) });
        self.run_install("file", read, window, cx);
    }

    /// A file dropped on the window: a `.wings-plugin` opens Settings, Plugins and installs, as dropping one on the
    /// desktop's window does. Anything else dropped does nothing.
    pub(super) fn drop_package(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = paths.paths().iter().find(|path| is_package(path)).cloned() else {
            return;
        };
        self.open_settings(window, cx);
        if let Some(dialog) = &mut self.settings {
            dialog.section = Section::Plugins;
        }
        if self.manage.installing.is_none() {
            self.install_file(file, window, cx);
        }
        cx.notify_workspace();
    }

    /// The README of the plugin, parsed, read again when its version changes, as the desktop's `plugin_readme`.
    pub(super) fn plugin_readme(&self, view: &PluginView) -> Option<Rc<Vec<markdown::Block>>> {
        let mut cached = self.manage.readme.borrow_mut();
        if let Some(readme) = cached.as_ref().filter(|readme| {
            readme.id == view.manifest.id && readme.version == view.manifest.version
        }) {
            return readme.blocks.clone();
        }
        // Only ids of installed plugins get a folder, so the id can't point anywhere else.
        let dir = self
            .plugin_env
            .store
            .as_ref()?
            .lock()
            .unwrap()
            .dir(&view.manifest.id);
        let blocks = dir
            .and_then(|dir| read_readme(&dir))
            .map(|text| Rc::new(markdown::parse(&text)));
        *cached = Some(Readme {
            id: view.manifest.id.clone(),
            version: view.manifest.version.clone(),
            blocks: blocks.clone(),
        });
        blocks
    }

    /// Waits for the package, installs it, shows it, and opens its review when it isn't on yet.
    fn run_install(
        &mut self,
        kind: &'static str,
        package: Task<Result<(Vec<u8>, Source), String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manage.installing = Some(kind);
        self.manage.error = None;
        cx.notify_workspace();
        let task = cx.spawn_in(window, async move |this, cx| {
            let package = package.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.manage.installing = None;
                match package.and_then(|(bytes, source)| {
                    this.install_package(&bytes, source, None, window, cx)
                }) {
                    Ok(view) => {
                        this.manage.selected = Some(view.manifest.id.clone());
                        if kind == "link"
                            && let Some(dialog) = &this.settings
                        {
                            dialog.link.update(cx, |field, _| field.text.clear());
                            this.manage.adding_link = false;
                        }
                        // A new plugin, or one whose update asks for more, waits for you to approve it.
                        if !view.approved || !view.enabled {
                            this.queue_reviews([view], cx);
                        }
                        this.install_missing_companions(window, cx);
                    }
                    Err(error) => this.manage.error = Some(error),
                }
                this.install_next_official(window, cx);
                cx.notify_workspace();
            });
        });
        task.detach();
    }

    /// The switch of a plugin: on asks for its review first unless what it asks for is approved.
    pub(super) fn toggle_plugin(
        &mut self,
        view: PluginView,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if on && !view.approved {
            self.queue_reviews([view], cx);
            cx.notify_workspace();
            return;
        }
        let id = view.manifest.id.clone();
        let shown = on.then(|| Grant::of(&view.manifest));
        let result = self.set_plugin_enabled(&id, on, shown, window, cx);
        self.note_row(&id, result.map(drop));
    }

    /// Approves the plugin the review shows, with what it showed, and moves on to the next one.
    pub(super) fn approve_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Before the review has been up its moment, Turn on does nothing.
        let Some(shown) = self
            .manage
            .reviews
            .first()
            .filter(|_| self.manage.review_armed)
            .cloned()
        else {
            return;
        };
        let id = shown.manifest.id.clone();
        let result =
            self.set_plugin_enabled(&id, true, Some(Grant::of(&shown.manifest)), window, cx);
        self.note_row(&id, result.map(drop));
        self.next_review(cx);
    }

    /// Closes the review shown, leaving the plugin off: Cancel, or Not now with more waiting.
    pub(super) fn skip_review(&mut self, cx: &mut Context<Self>) {
        self.next_review(cx);
    }

    /// Opens Settings, Plugins with the plugin's review, as the desktop does for `wings plugin enable` and new installs.
    pub(super) fn review_plugin(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self
            .plugin_views()
            .into_iter()
            .find(|view| view.manifest.id == id)
        else {
            return;
        };
        self.open_settings(window, cx);
        if let Some(dialog) = &mut self.settings {
            dialog.section = Section::Plugins;
        }
        self.manage.selected = Some(id.to_owned());
        self.queue_reviews([view], cx);
        cx.notify_workspace();
    }

    /// Opens Settings, Plugins at the plugin `id`: its own page when it is installed (to turn it on), else Browse with its id
    /// in the search, for a plugin the chat offers and nobody installed.
    pub(super) fn show_plugin_in_settings(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let installed = self.plugin_views().iter().any(|view| view.manifest.id == id);
        self.open_settings(window, cx);
        if let Some(dialog) = &mut self.settings {
            dialog.section = Section::Plugins;
            if !installed {
                dialog.search.update(cx, |field, _| field.text = id.to_owned());
            }
        }
        if installed {
            self.manage.selected = Some(id.to_owned());
        } else {
            self.manage.selected = None;
            self.manage.tab = super::plugin_manage_ui::PluginsTab::Browse;
        }
        cx.notify_workspace();
    }

    pub(super) fn remove_plugin_now(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let result = self.remove_plugin(id, window, cx);
        if result.is_ok() {
            self.manage.removing = None;
        }
        self.note_row(id, result);
    }

    /// Shows an action's error under the plugin, or clears the last one.
    fn note_row(&mut self, id: &str, result: Result<(), String>) {
        match result {
            Ok(()) => self.manage.row_error.remove(id),
            Err(error) => self.manage.row_error.insert(id.to_owned(), error),
        };
    }

    /// Reinstalls GitHub plugins from their newest release or default branch, one after another as the desktop's Update
    /// all does, then asks to review each that now asks for more access.
    pub(super) fn update_plugins(
        &mut self,
        ids: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Ok(store) = self.store() else {
            return;
        };
        for id in &ids {
            self.manage.busy.insert(id.clone());
            self.manage.row_error.remove(id);
        }
        cx.notify_workspace();
        let task = cx.spawn_in(window, async move |this, cx| {
            let mut asking = Vec::new();
            for id in ids {
                let source = store.lock().unwrap().source(&id);
                let download = cx
                    .background_executor()
                    .spawn(async move {
                        let (repo, folder) = store::update_source(source)?;
                        let bytes = store::download_github(&repo, folder.as_deref())?;
                        Ok::<_, String>((bytes, Source::Github { repo, folder }))
                    })
                    .await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.manage.busy.remove(&id);
                    let result = download.and_then(|(bytes, source)| {
                        this.install_package(&bytes, source, Some(&id), window, cx)
                    });
                    match result {
                        Ok(view) => {
                            this.manage.updates.remove(&id);
                            if !view.approved {
                                asking.push(view);
                            }
                        }
                        Err(error) => {
                            this.manage.row_error.insert(id.clone(), error);
                        }
                    }
                    this.install_missing_companions(window, cx);
                    cx.notify_workspace();
                });
            }
            let _ = this.update(cx, |this, cx| {
                this.queue_reviews(asking, cx);
                cx.notify_workspace();
            });
        });
        task.detach();
    }

    /// Starts the desktop-matched cadence. A check due while unfocused waits for activation instead of doing network work.
    pub(super) fn start_plugin_update_checks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.manage.plugin_timer = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(FIRST_CHECK_AFTER).await;
            let mut first = true;
            loop {
                if this
                    .update_in(cx, |this, window, cx| {
                        this.install_missing_companions(window, cx);
                        if this.window_active {
                            this.check_plugin_updates(false, cx);
                        } else {
                            this.manage.check_due = true;
                        }
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor()
                    .timer(if first {
                        CHECK_EVERY - FIRST_CHECK_AFTER
                    } else {
                        CHECK_EVERY
                    })
                    .await;
                first = false;
            }
        }));
    }

    /// Asks GitHub for installed releases and the official catalogue. The manual and automatic paths share this work.
    pub(super) fn check_plugin_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        // Headless tests supply a source explicitly, never contact the real catalogue on their fake clock.
        #[cfg(test)]
        if self.manage.update_source.is_none() {
            return;
        }
        if self.manage.checking {
            return;
        }
        let asked: Vec<(String, String, String, Option<String>)> = self
            .plugin_views()
            .into_iter()
            .filter(|view| !view.dev)
            .filter_map(|view| match view.source {
                Some(Source::Github { repo, folder }) => {
                    Some((view.manifest.id, view.manifest.version, repo, folder))
                }
                _ => None,
            })
            .collect();
        self.manage.checking = true;
        cx.notify_workspace();
        let source = self.updates_source();
        // Every plugin and the catalogue at once, as the desktop's `Promise.all`: a check waits for the slowest answer,
        // not for the sum of a dozen round trips to GitHub.
        let found = cx.background_executor().spawn(async move {
            std::thread::scope(|scope| {
                let offered = scope.spawn(|| source.available());
                let versions = asked
                    .iter()
                    .map(|(id, version, repo, folder)| {
                        let source = &source;
                        scope.spawn(move || {
                            let latest = source.latest(repo, folder.as_deref());
                            (
                                id.clone(),
                                latest.map(|latest| {
                                    latest.filter(|latest| {
                                        store::newer_version(version, Some(&latest.version)).is_some()
                                    })
                                }),
                            )
                        })
                    })
                    .collect::<Vec<_>>()
                    .into_iter()
                    .map(|lookup| lookup.join().unwrap())
                    .collect::<Vec<_>>();
                (versions, offered.join().unwrap())
            })
        });
        self.manage.plugin_check = Some(cx.spawn(async move |this, cx| {
            let (found, offered) = found.await;
            let _ = this.update(cx, |this, cx| {
                this.manage.checking = false;
                let installed: HashSet<_> = this
                    .plugin_views()
                    .into_iter()
                    .map(|view| view.manifest.id)
                    .collect();
                let mut fresh = Vec::new();
                let mut found_updates = Vec::new();
                let mut failures = 0;
                let mut asked_count = 0;
                for (id, latest) in found {
                    if !installed.contains(&id) {
                        continue;
                    }
                    asked_count += 1;
                    if latest.is_ok() {
                        this.manage.needs_wings.remove(&id);
                    }
                    match latest {
                        Ok(Some(store::Latest { version, needs_wings: Some(wings) })) => {
                            this.manage.updates.remove(&id);
                            this.manage.needs_wings.insert(id, NeedsWings { version, wings });
                        }
                        Ok(Some(store::Latest { version, .. })) => {
                            found_updates.push((id.clone(), version.clone()));
                            if !manual && this.manage.announced.insert(format!("{id}@{version}")) {
                                fresh.push((id.clone(), version.clone()));
                            }
                            this.manage.updates.insert(id, version);
                        }
                        Ok(None) => {
                            this.manage.updates.remove(&id);
                        }
                        Err(error) => {
                            failures += 1;
                            this.manage.row_error.insert(id, error);
                        }
                    }
                }
                this.manage.available_error = offered.as_ref().err().cloned();
                if let Ok(available) = offered {
                    let unseen: Vec<_> = available
                        .iter()
                        .filter(|plugin| !installed.contains(&plugin.id))
                        .filter(|plugin| !this.prefs.seen_plugins.contains(&plugin.id))
                        .cloned()
                        .collect();
                    let mut changed_seen = false;
                    for plugin in &available {
                        if !this.prefs.seen_plugins.contains(&plugin.id) {
                            this.prefs.seen_plugins.push(plugin.id.clone());
                            changed_seen = true;
                        }
                    }
                    this.manage.available = available;
                    if !unseen.is_empty() {
                        this.manage.announce(Announcement {
                            title: if unseen.len() == 1 {
                                format!("New plugin: {}", unseen[0].name)
                            } else {
                                format!("{} new plugins", unseen.len())
                            },
                            body: if unseen.len() == 1 {
                                unseen[0].description.clone()
                            } else {
                                unseen
                                    .iter()
                                    .map(|plugin| plugin.name.as_str())
                                    .collect::<Vec<_>>()
                                    .join(", ")
                            },
                            review: Review::Available,
                        });
                    }
                    if changed_seen {
                        this.save(cx);
                    }
                }
                if !manual && !fresh.is_empty() {
                    this.notification_sound(false);
                    this.manage.announce(Announcement {
                        title: if fresh.len() == 1 {
                            let name = this
                                .plugin_views()
                                .into_iter()
                                .find(|view| view.manifest.id == fresh[0].0)
                                .map_or_else(|| fresh[0].0.clone(), |view| view.manifest.name);
                            format!("{} {} is available", name, fresh[0].1)
                        } else {
                            "Plugin updates available".into()
                        },
                        body: if fresh.len() == 1 {
                            String::new()
                        } else {
                            fresh
                                .iter()
                                .filter_map(|(id, version)| {
                                    this.plugin_views()
                                        .into_iter()
                                        .find(|view| view.manifest.id == *id)
                                        .map(|view| format!("{} {version}", view.manifest.name))
                                })
                                .collect::<Vec<_>>()
                                .join(", ")
                        },
                        review: Review::Installed(fresh[0].0.clone()),
                    });
                }
                if manual {
                    if asked_count > 0 && failures == asked_count {
                        this.show_notice(
                            "Couldn't check for plugin updates".into(),
                            String::new(),
                            cx,
                        );
                    } else if found_updates.is_empty() && !this.manage.needs_wings.is_empty() {
                        let waiting: Vec<_> = this
                            .plugin_views()
                            .into_iter()
                            .filter_map(|view| {
                                let needs = this.manage.needs_wings.get(&view.manifest.id)?;
                                Some(format!("{} {}", view.manifest.name, needs.words()))
                            })
                            .collect();
                        this.show_notice(
                            "Update Wings to update your plugins".into(),
                            waiting.join(", "),
                            cx,
                        );
                    } else if found_updates.is_empty() {
                        this.show_notice("All plugins are up to date".into(), String::new(), cx);
                    }
                }
                cx.notify_workspace();
            });
        }));
    }
}

/// What the screenshots put on screen without a download or an agent.
#[cfg(feature = "test-support")]
impl Workspace {
    /// Settings, Plugins with `selected` open and `updates` found, as `(plugin, version)`.
    pub fn show_plugins(
        &mut self,
        selected: &str,
        updates: &[(&str, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_settings(window, cx);
        if let Some(dialog) = &mut self.settings {
            dialog.section = Section::Plugins;
        }
        self.manage.selected = Some(selected.to_owned());
        for (id, version) in updates {
            self.manage
                .updates
                .insert((*id).to_owned(), (*version).to_owned());
        }
        cx.notify_workspace();
    }

    /// Settings, Plugins as a list: the tab (`installed`, `browse` or `updates`), what is typed in the search, the menu
    /// open (`add`, or a plugin's id), the official plugins Browse lists and `updates` found, as `(plugin, version)`.
    pub fn show_plugins_list(
        &mut self,
        tab: &str,
        query: &str,
        menu: Option<&str>,
        available: Vec<Available>,
        updates: &[(&str, &str)],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use super::plugin_manage_ui::{PluginMenu, PluginsTab};
        self.open_settings(window, cx);
        if let Some(dialog) = &mut self.settings {
            dialog.section = Section::Plugins;
            dialog.search.update(cx, |field, _| field.text = query.to_owned());
        }
        self.manage.selected = None;
        self.manage.tab = match tab {
            "browse" => PluginsTab::Browse,
            "updates" => PluginsTab::Updates,
            _ => PluginsTab::Installed,
        };
        self.manage.menu = menu.map(|menu| match menu {
            "add" => PluginMenu::Add,
            id => PluginMenu::Row(id.to_owned()),
        });
        self.manage.available = available;
        for (id, version) in updates {
            self.manage.updates.insert((*id).to_owned(), (*version).to_owned());
        }
        cx.notify_workspace();
    }

    /// A plugin's newer `version` that needs the newer Wings `wings`.
    pub fn show_plugin_needs_wings(&mut self, id: &str, version: &str, wings: &str, cx: &mut Context<Self>) {
        self.manage.updates.remove(id);
        self.manage.needs_wings.insert(id.to_owned(), NeedsWings { version: version.to_owned(), wings: wings.to_owned() });
        cx.notify_workspace();
    }

    /// Settings, Plugins after a check that couldn't load the official list for `error`, or one that loaded it.
    pub fn show_catalogue_error(&mut self, error: Option<&str>, cx: &mut Context<Self>) {
        self.manage.available_error = error.map(str::to_owned);
        cx.notify_workspace();
    }

    /// Settings, Plugins while a check for updates runs, or not.
    pub fn show_plugin_check(&mut self, checking: bool, cx: &mut Context<Self>) {
        self.manage.checking = checking;
        cx.notify_workspace();
    }

    /// The review of `id`, as installing it or `wings plugin enable` opens it.
    pub fn show_plugin_review(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.review_plugin(id, window, cx);
    }

    /// An agent's setup command waiting for you; Allow arms after its moment.
    pub fn show_setup_approval(
        &mut self,
        project: &str,
        pane: &str,
        current: Option<&str>,
        proposed: &str,
        cx: &mut Context<Self>,
    ) {
        // Nobody waits for this answer.
        let _ = self.ask_setup_approval(
            project.into(),
            pane.into(),
            current.map(Into::into),
            proposed.into(),
            cx,
        );
    }

    /// Closes Settings and anything over it, for the next screenshot.
    pub fn close_dialogs(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.manage.reviews.clear();
        self.setup_asks.queue.clear();
        cx.notify_workspace();
    }
}

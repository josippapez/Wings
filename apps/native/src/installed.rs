//! The plugins installed and turned on, found and started for the native app.
//!
//! The rules are the desktop's, because the code is: `wings-plugins` reads the desktop's plugin folder and its
//! `plugins.json` (which plugins are on, and whether their permissions are approved), so a plugin loads here exactly
//! when it would there. Finding them only reads: installing, turning on, approving and removing go through the
//! window's `Store` (`workspace/plugin_manage.rs`), which writes `plugins.json` as the desktop does. A plugin shares the
//! desktop's data too: its main and pages get the desktop's storage root and the install scope `plugins.json` names,
//! so what the desktop saved for it is what it reads.
//!
//! A plugin runs here only if it ships a native build, which sits beside its web one in `dist/native/` and is
//! WebAssembly, written in Rust: `main.wasm` is its main, and a view that opens as a tab and sets `newTab` (what the
//! desktop's + menu lists) has a page at `<page>.wasm` for the page file its manifest names, `dist/board.html` being
//! `board.wasm`; so does each of its sidebars (`contributes.sidebars`), which opens in the right-hand panel. A plugin
//! built for JavaScript (`dist/native/main.js`, or a main that isn't a `.wasm`) isn't started and isn't found here;
//! Settings → Plugins says it needs an update (`Workspace::built_for_javascript`).
//!
//! A debug build can also run the plugins of a folder it is given (`--plugins-dev-root`), as the desktop's debug builds
//! run the repo's `plugins/`: they are always on and approved, and one the desktop has never run stores what it saves
//! under the scope `dev`, since this never writes `plugins.json` to give it one.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use wings_plugins::{loading, manifest::Plugin, store::Store};

use crate::{
    host::PluginPaths,
    page::{
        plugin::{Access, Env, Handover, PluginConfig, PluginHost},
        runtime::Event,
    },
};

/// The Wings a plugin's `minWingsVersion` is checked against. It went on from the desktop app's version at 0.2.24.
pub const WINGS_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The folder of a plugin's native build.
const NATIVE_DIR: &str = "dist/native";

/// The scope of a dev plugin the desktop has no record of.
pub const DEV_SCOPE: &str = "dev";

/// A plugin the desktop runs and that has a native build, before it is started.
#[derive(Clone)]
pub struct Found {
    pub id: String,
    pub name: String,
    /// The install scope its storage lives under, from `plugins.json`.
    pub scope: String,
    pub main: PathBuf,
    pub pages: Vec<FoundPage>,
    /// Its pages for the right-hand sidebar, which open from a title bar button.
    pub sidebars: Vec<FoundPage>,
    /// Its page for Wings Settings, which `wings.openSettings` shows.
    pub settings: Option<FoundPage>,
    /// The entries Settings lists for that page, when the plugin splits it (`contributes.settings.pages`).
    pub settings_pages: Vec<wings_plugins::manifest::SettingsSubPage>,
    /// The plugin as the desktop loads it: what every call it makes is checked against.
    pub plugin: Plugin,
    /// One of Wings' own plugins.
    pub builtin: bool,
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Found")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("scope", &self.scope)
            .field("main", &self.main)
            .field("pages", &self.pages)
            .field("sidebars", &self.sidebars)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPage {
    /// The view's id in the manifest.
    pub id: String,
    pub title: String,
    pub bundle: PathBuf,
    /// Opening it again opens another tab, instead of showing the one in this project.
    pub multiple: bool,
    /// Offered as a new tab. A view without it opens only through `wings.openView`.
    pub new_tab: bool,
}

/// A plugin that is running: its main, and the pages it can open.
pub struct Installed {
    pub id: String,
    pub name: String,
    pub host: Arc<PluginHost>,
    pub pages: Vec<Page>,
    /// Its right-hand sidebar pages.
    pub sidebars: Vec<Sidebar>,
    /// Its page for Wings Settings.
    pub settings: Option<Sidebar>,
    /// The entries Settings lists for it, each the same module shown with `{ page: id }`. Empty for a single page.
    pub settings_pages: Vec<wings_plugins::manifest::SettingsSubPage>,
    /// The plugin as the desktop loads it, with its icon's SVG.
    pub plugin: Plugin,
    /// One of Wings' own plugins.
    pub builtin: bool,
}

/// A page of the right-hand sidebar.
pub struct Sidebar {
    pub id: String,
    pub title: String,
    pub source: Arc<str>,
}

pub struct Page {
    pub id: String,
    pub title: String,
    pub multiple: bool,
    pub new_tab: bool,
    /// The page's bundle, read when the plugin started so that it and the main are of one version.
    pub source: Arc<str>,
}

/// A frame's native build in the plugin in `dir`: `dist/native/<name>.wasm`, if that file is there and inside the
/// plugin folder, links followed.
pub(crate) fn frame_file(dir: &Path, name: &str) -> Option<PathBuf> {
    loading::resolve(dir, &format!("{NATIVE_DIR}/{name}.wasm")).filter(|file| file.is_file())
}

/// Every module the plugins in `paths` have, turned on or not: the `.wasm` files in each one's `dist/native`, whose
/// compiled code `wasm::prune_compiled` keeps.
pub fn modules(paths: &PluginPaths) -> Vec<PathBuf> {
    let store = load_store(paths);
    store
        .list()
        .iter()
        .filter_map(|listed| store.dir(&listed.manifest.id))
        .filter_map(|dir| std::fs::read_dir(dir.join(NATIVE_DIR)).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| path.extension().is_some_and(|extension| extension == "wasm"))
        .collect()
}

/// The source of the frame whose own build is `bundle` (`dist/native/<page>.wasm`, or `main.wasm`) in the plugin in
/// `dir`: its module (`runtime::wasm`), only if that file is inside the plugin's folder. A script is no frame source.
pub fn page_source(dir: &Path, bundle: &Path) -> std::io::Result<String> {
    use crate::page::runtime::wasm::MARKER;
    let module = bundle
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| frame_file(dir, stem));
    match module {
        Some(module) => Ok(format!("{MARKER}{}", module.display())),
        None => Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the frame has no WebAssembly module in the plugin's folder",
        )),
    }
}

/// The plugins that are installed, turned on, approved and have a native build, by name. Plugins the desktop skips
/// (too new for it, broken, not built) never show up, as `wings-plugins` skips them while loading.
pub fn discover(paths: &PluginPaths) -> Vec<Found> {
    discover_in(&load_store(paths))
}

/// The plugin store at `paths`, read with this Wings' version, which the window keeps and changes.
pub fn load_store(paths: &PluginPaths) -> Store {
    wings_plugins::set_wings_version(WINGS_VERSION);
    Store::load(paths.dir.clone(), paths.state.clone(), paths.dev.as_deref())
}

/// `discover`, of a store already loaded. It never writes `plugins.json`.
pub fn discover_in(store: &Store) -> Vec<Found> {
    store
        .list()
        .into_iter()
        .filter_map(|listed| {
            let id = &listed.manifest.id;
            let plugin = store.active(id)?;
            let main = frame_file(&plugin.dir, "main")?;
            // A dev plugin the desktop has never run has no scope on file, and this never writes one.
            let scope = store
                .known_storage_scope(id)
                .or_else(|| listed.dev.then(|| DEV_SCOPE.to_owned()))?;
            let bundle = |page: &str| {
                let stem = Path::new(page).file_stem()?.to_str()?;
                frame_file(&plugin.dir, stem)
            };
            let contributes = &plugin.manifest.contributes;
            let pages = contributes
                .views
                .iter()
                .filter(|view| view.opens.iter().any(|place| place == "tab"))
                .filter_map(|view| {
                    Some(FoundPage {
                        id: view.id.clone(),
                        title: view.title.clone(),
                        bundle: bundle(&view.page)?,
                        multiple: view.multiple,
                        new_tab: view.new_tab,
                    })
                })
                .collect();
            let sidebars = contributes
                .sidebars
                .iter()
                .filter_map(|sidebar| {
                    Some(FoundPage {
                        id: sidebar.id.clone(),
                        title: sidebar.title.clone(),
                        bundle: bundle(&sidebar.page)?,
                        multiple: false,
                        new_tab: false,
                    })
                })
                .collect();
            let settings = contributes.settings.as_ref().and_then(|settings| {
                Some(FoundPage {
                    id: "settings".into(),
                    title: format!("{} settings", plugin.manifest.name),
                    bundle: bundle(&settings.page)?,
                    multiple: false,
                    new_tab: false,
                })
            });
            Some(Found {
                id: id.clone(),
                name: plugin.manifest.name.clone(),
                scope,
                main,
                pages,
                sidebars,
                settings,
                settings_pages: contributes.settings.as_ref().map(|settings| settings.pages.clone()).unwrap_or_default(),
                builtin: store.is_builtin(id),
                plugin,
            })
        })
        .collect()
}

/// Starts each plugin's main with the desktop's storage root and its scope, and gives its frames `env` to ask for what
/// its manifest grants. A plugin that can't be read or started is skipped with a line on stderr, and so is a page that
/// can't be read.
pub fn start(found: Vec<Found>, paths: &PluginPaths, env: &Arc<dyn Env>) -> Vec<Installed> {
    start_with(found, paths, env, None)
}

/// `start` for a plugin that was updated or restarted, whose run before handed on the programs its frames left running
/// (`PluginHost::hand_over`): its new run takes them before its main starts, as it takes those the terminal server kept
/// from Wings' run before this one (`PluginHost::take_left_jobs`).
pub fn start_with(
    found: Vec<Found>,
    paths: &PluginPaths,
    env: &Arc<dyn Env>,
    mut handover: Option<Handover>,
) -> Vec<Installed> {
    found
        .into_iter()
        .filter_map(|found| {
            let id = found.id;
            let dir = &found.plugin.dir;
            let read_page = |bundle: &Path| {
                page_source(dir, bundle)
                    .inspect_err(|error| eprintln!("[plugins] {id}: {}: {error}", bundle.display()))
                    .ok()
            };
            let main = page_source(dir, &found.main)
                .inspect_err(|error| eprintln!("[plugins] {id}: {}: {error}", found.main.display()))
                .ok()?;
            // Wings' own Browser lends the extensions added in it to the plugins whose manifests may use them.
            if found.builtin && id == "browser" {
                crate::web::extensions::set_lender(crate::web::Profile::of(&id, &found.scope, &paths.storage));
            }
            crate::web::extensions::lend_to(&id, &found.scope, wings_plugins::permissions::may_use_browser_extensions(&found.plugin));
            let host = Arc::new(PluginHost::with_access(
                PluginConfig {
                    id: id.clone(),
                    root: paths.storage.clone(),
                    scope: found.scope,
                },
                Access {
                    plugin: found.plugin.clone(),
                    builtin: found.builtin,
                    env: env.clone(),
                },
            ));
            if let Some(handover) = handover.take() {
                host.take_handover(handover);
            }
            // Before any of its pages opens, so the page of a tab whose program the terminal server kept finds it.
            host.take_left_jobs();
            let reported = id.clone();
            host.keep_main(
                main.into(),
                Arc::new(move |event| {
                    if let Event::Error { message, .. } = event {
                        crate::page::log::line(&reported, "main", &message);
                    }
                }),
            )
            .inspect_err(|error| eprintln!("[plugins] {id}: main didn't start: {error}"))
            .ok()?;
            let pages = found
                .pages
                .iter()
                .filter_map(|page| {
                    Some(Page {
                        id: page.id.clone(),
                        title: page.title.clone(),
                        multiple: page.multiple,
                        new_tab: page.new_tab,
                        source: read_page(&page.bundle)?.into(),
                    })
                })
                .collect();
            let sidebars = found
                .sidebars
                .iter()
                .filter_map(|sidebar| {
                    Some(Sidebar {
                        id: sidebar.id.clone(),
                        title: sidebar.title.clone(),
                        source: read_page(&sidebar.bundle)?.into(),
                    })
                })
                .collect();
            let settings = found.settings.as_ref().and_then(|settings| {
                Some(Sidebar {
                    id: settings.id.clone(),
                    title: settings.title.clone(),
                    source: read_page(&settings.bundle)?.into(),
                })
            });
            Some(Installed {
                id,
                name: found.name,
                host,
                pages,
                sidebars,
                settings,
                settings_pages: found.settings_pages,
                plugin: found.plugin,
                builtin: found.builtin,
            })
        })
        .collect()
}

/// A page of a running plugin that can be placed on a project's page, with the plugin that runs it.
#[derive(Clone)]
pub struct BlockPage {
    pub plugin: String,
    pub id: String,
    pub title: String,
    /// The icon its manifest names, and its plugin's own SVG, drawn by `icons::plugin_glyph`.
    pub icon: String,
    pub icon_svg: Option<String>,
    /// The least height in points, within the manifest's range.
    pub min_height: u32,
    pub host: Arc<PluginHost>,
    pub source: Arc<str>,
}

/// The blocks of `installed` that have a native build (`dist/native/<page>.wasm`), read now.
pub fn blocks(installed: &Installed) -> Vec<BlockPage> {
    let (least, most) = wings_plugins::manifest::BLOCK_MIN_HEIGHT;
    installed
        .plugin
        .manifest
        .contributes
        .blocks
        .iter()
        .filter_map(|block| {
            let stem = Path::new(&block.page).file_stem()?.to_str()?;
            let file = frame_file(&installed.plugin.dir, stem)?;
            Some(BlockPage {
                plugin: installed.id.clone(),
                id: block.id.clone(),
                title: block.title.clone(),
                icon: block.icon.clone(),
                icon_svg: installed.plugin.icon_svg.clone(),
                min_height: block.min_height.unwrap_or(160).clamp(least, most),
                host: installed.host.clone(),
                source: page_source(&installed.plugin.dir, &file)
                    .ok()?
                    .into(),
            })
        })
        .collect()
}

/// The popover page of `installed`'s sidebar `sidebar`, shown under its title bar button: its native build
/// (`dist/native/<page>.wasm`), read now, and its size in points.
pub fn popover(installed: &Installed, sidebar: &str) -> Option<(Arc<str>, u32, u32)> {
    let contributes = &installed.plugin.manifest.contributes;
    let popover = contributes
        .sidebars
        .iter()
        .find(|page| page.id == sidebar)?
        .popover
        .as_ref()?;
    let stem = Path::new(&popover.page).file_stem()?.to_str()?;
    let file = frame_file(&installed.plugin.dir, stem)?;
    let source = page_source(&installed.plugin.dir, &file).ok()?;
    Some((source.into(), popover.width, popover.height))
}

/// Installed plugins on disk for tests and the screenshot example.
#[cfg(any(test, feature = "test-support"))]
pub mod fixture;
#[cfg(test)]
mod tests;

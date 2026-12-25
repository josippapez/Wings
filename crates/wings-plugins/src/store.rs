//! Installing, turning on and off, and removing plugins. A package is a `.wings-plugin` file: a zip with
//! `wings-plugin.json` at its root, or one folder down like GitHub's source zips.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    exec, loading, log_line,
    manifest::{Contributes, Manifest, Permissions, Plugin},
    paths::{canonical, file_name_ok},
    permissions,
};

const MAX_FILES: usize = 2_000;
const MAX_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
    /// Installed from a `.wings-plugin` file.
    File,
    /// Installed from a GitHub repo, `owner/name`, or from `folder` in it, like `plugins/hud` in a repo that
    /// holds several plugins.
    Github {
        repo: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        folder: Option<String>,
    },
}

/// What the user agreed to: the access a plugin asks for and what it adds, like MCP tools.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    permissions: Permissions,
    contributes: Contributes,
}

impl Grant {
    /// What the manifest asks for: what an approval dialog shows, and what turning the plugin on approves.
    pub fn of(manifest: &Manifest) -> Self {
        Self { permissions: manifest.permissions.clone(), contributes: manifest.contributes.clone() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    enabled: bool,
    /// The plugin only runs while its manifest asks for exactly what was approved.
    approved: Option<Grant>,
    source: Source,
    /// Names of the keychain secrets it stored, so they go when it does.
    #[serde(default)]
    secrets: Vec<String>,
    /// Namespaces its keychain secrets. A new install from somewhere else gets a new one, so it can't
    /// reach the old plugin's tokens even if deleting them failed.
    #[serde(default = "new_scope")]
    scope: String,
    /// A plugin folder the user linked (`cargo wings-plugin dev`) and runs in place, instead of a copy in the plugins
    /// folder. `source` stays `File` for these: a new kind would make an older build drop the whole state file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<PathBuf>,
}

/// Unique, not secret: it only has to differ between installs.
fn new_scope() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}{:x}", COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Where a plugin's secrets live, and the names it's known to have stored.
#[derive(Debug)]
pub struct SecretScope {
    pub scope: String,
    pub names: Vec<String>,
}

impl Entry {
    fn new(source: Source) -> Self {
        Self { enabled: false, approved: None, source, secrets: Vec::new(), scope: new_scope(), folder: None }
    }
}

/// A plugin as the manager shows it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginView {
    #[serde(flatten)]
    pub manifest: Manifest,
    pub enabled: bool,
    /// False until the user approves this version's permissions, and again after an update changes them.
    pub approved: bool,
    pub source: Option<Source>,
    /// The checked SVG markup of the manifest's `icon`. The UI draws it only as a CSS mask.
    pub icon_svg: Option<String>,
    /// Loaded from the repo's `plugins/` folder by a dev build: always approved, can't be removed.
    pub dev: bool,
    /// The folder a linked plugin runs from.
    pub folder: Option<PathBuf>,
}

/// What `Store::link` did, for the caller to tell the UI and Claude's sessions.
#[derive(Debug)]
pub struct Linked {
    pub view: PluginView,
    /// A new link or a changed grant: the UI should open the approval.
    pub review: bool,
    /// Its MCP tools, their instructions or whether they're offered changed.
    pub tools_changed: bool,
}

pub struct Store {
    root: PathBuf,
    state_file: PathBuf,
    plugins: HashMap<String, Plugin>,
    entries: HashMap<String, Entry>,
    dev: HashSet<String>,
}

impl Store {
    /// Installed plugins from `root`, plus the repo's plugins in dev builds, which replace installed copies.
    pub fn load(root: PathBuf, state_file: PathBuf, dev_root: Option<&Path>) -> Self {
        let entries = fs::read_to_string(&state_file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut store = Self { plugins: HashMap::new(), root, state_file, entries, dev: HashSet::new() };
        store.plugins = loading::discover(std::slice::from_ref(&store.root));
        for (id, folder) in store.entries.iter().filter_map(|(id, e)| Some((id.clone(), e.folder.clone()?))) {
            match loading::load(&folder) {
                Ok(plugin) => {
                    store.plugins.insert(id, plugin);
                }
                Err(e) => log_line!("[plugins] skipped linked {}: {e}", folder.display()),
            }
        }
        if let Some(dev) = dev_root {
            for (id, plugin) in loading::discover(&[dev.to_path_buf()]) {
                store.dev.insert(id.clone());
                store.plugins.insert(id, plugin);
            }
        }
        store
    }

    pub fn list(&self) -> Vec<PluginView> {
        let mut list: Vec<PluginView> = self.plugins.keys().filter_map(|id| self.view(id)).collect();
        list.sort_by_key(|p| p.manifest.name.to_lowercase());
        list
    }

    pub fn view(&self, id: &str) -> Option<PluginView> {
        let plugin = self.plugins.get(id)?;
        let entry = self.entries.get(id);
        let dev = self.dev.contains(id);
        Some(PluginView {
            manifest: plugin.manifest.clone(),
            // Dev plugins start on, unless their manifest says they start off; everything else starts off until you
            // approve it.
            enabled: entry.map_or(dev && !plugin.manifest.starts_off, |e| e.enabled),
            approved: dev || entry.and_then(|e| e.approved.as_ref()) == Some(&Grant::of(&plugin.manifest)),
            source: entry.map(|e| e.source.clone()),
            icon_svg: plugin.icon_svg.clone(),
            dev,
            folder: entry.and_then(|e| e.folder.clone()),
        })
    }

    /// The plugin, if it's turned on and its permissions are approved. Everything a plugin does goes through this.
    pub fn active(&self, id: &str) -> Option<Plugin> {
        let view = self.view(id)?;
        (view.enabled && view.approved).then(|| self.plugins[id].clone())
    }

    /// Where the plugin's files are.
    pub fn dir(&self, id: &str) -> Option<PathBuf> {
        self.plugins.get(id).map(|p| p.dir.clone())
    }

    pub fn source(&self, id: &str) -> Option<Source> {
        self.entries.get(id).map(|e| e.source.clone())
    }

    /// One of Wings' own plugins: installed from a folder of the Wings repo's `plugins/`, or loaded from it by a dev build.
    pub fn is_builtin(&self, id: &str) -> bool {
        self.dev.contains(id) || self.official_folder(id).is_some_and(|folder| folder.starts_with("plugins/"))
    }

    /// The folder of the Wings repo that `id` is installed from, `None` for an install from anywhere else.
    fn official_folder(&self, id: &str) -> Option<&str> {
        match &self.entries.get(id)?.source {
            Source::Github { repo, folder: Some(folder) } if is_official_repo(repo) => Some(folder),
            _ => None,
        }
    }

    /// Unpacks a package and installs it, replacing an older version. The previous approval carries over only
    /// for a reinstall from the same GitHub repo, and still only counts if the new version asks for the same
    /// access and adds the same things. A file can come from anyone, so a file install always asks again.
    /// `expected_id` makes an update fail if the package turns out to be a different plugin. Also returns
    /// the secrets of a plugin it replaced from somewhere else, for the caller to delete. A newcomer gets a
    /// new secret scope either way, so it can't use them.
    pub fn install(&mut self, bytes: &[u8], source: Source, expected_id: Option<&str>) -> Result<(PluginView, Option<SecretScope>), String> {
        let staging = self.root.with_file_name(format!(".plugin-install-{}", std::process::id()));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let folder = match &source {
            Source::Github { folder, .. } => folder.as_deref(),
            Source::File => None,
        };
        let checked = unpack(bytes, &staging, folder).and_then(|()| loading::load(&staging));
        let id = match checked {
            Ok(plugin) if self.dev.contains(&plugin.manifest.id) => Err(format!("{} is loaded from the repo in this dev build", plugin.manifest.id)),
            Ok(plugin) if self.entries.get(&plugin.manifest.id).is_some_and(|e| e.folder.is_some()) => {
                Err(format!("{} is linked from a folder. Remove it first to install it", plugin.manifest.id))
            }
            Ok(plugin) if expected_id.is_some_and(|id| id != plugin.manifest.id) => {
                Err(format!("The update is a different plugin ({}), so it wasn't installed", plugin.manifest.id))
            }
            Ok(plugin) => Ok(plugin.manifest.id),
            Err(e) => Err(e),
        }
        .inspect_err(|_| {
            let _ = fs::remove_dir_all(&staging);
        })?;
        let dest = self.root.join(&id);
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&staging, &dest).map_err(|e| e.to_string())?;
        let plugin = loading::load(&dest)?;
        let (old, dropped) = match self.entries.remove(&id) {
            Some(e) if matches!(source, Source::Github { .. }) && e.source == source => (Some(e), None),
            Some(e) => (None, Some(SecretScope { scope: e.scope, names: e.secrets })),
            None => (None, None),
        };
        let approved = old.as_ref().and_then(|e| e.approved.clone());
        let enabled = old.as_ref().is_some_and(|e| e.enabled) && approved.as_ref() == Some(&Grant::of(&plugin.manifest));
        let (secrets, scope) = old.map_or_else(|| (Vec::new(), new_scope()), |e| (e.secrets, e.scope));
        self.entries.insert(id.clone(), Entry { enabled, approved, source, secrets, scope, folder: None });
        self.plugins.insert(id.clone(), plugin);
        self.approve_companions(None);
        self.save()?;
        Ok((self.view(&id).expect("just installed"), dropped))
    }

    /// Runs the plugin in `folder` where it is, and reads it again when it's already linked. A new link starts off
    /// and unapproved. An existing one keeps its approval for as long as the manifest asks for the same access
    /// and adds the same things. A folder that doesn't load leaves the plugin that's running as it was.
    pub fn link(&mut self, folder: &Path) -> Result<Linked, String> {
        let folder = canonical(folder).map_err(|e| format!("Couldn't read {}: {e}", folder.display()))?;
        let plugin = loading::load(&folder)?;
        let id = plugin.manifest.id.clone();
        let offered = |s: &Store| s.active(&id).map(|p| (p.manifest.contributes.mcp_tools, p.manifest.contributes.mcp_instructions));
        let (tools_before, old_grant) = (offered(self), self.plugins.get(&id).map(|p| Grant::of(&p.manifest)));
        let mut is_new = false;
        if self.dev.contains(&id) {
            // A debug build's own repo plugin: only to read it again.
            if canonical(&self.plugins[&id].dir).ok().as_deref() != Some(folder.as_path()) {
                return Err(format!("{id} is loaded from the repo in this dev build"));
            }
        } else {
            match self.entries.get(&id) {
                Some(e) if e.folder.as_deref() == Some(folder.as_path()) => {}
                Some(Entry { folder: Some(other), .. }) => return Err(format!("{id} is already linked from {}. Remove it first", other.display())),
                Some(_) => return Err(format!("{id} is installed from a file or GitHub. Remove it first to link a folder")),
                None => {
                    is_new = true;
                    self.entries.insert(id.clone(), Entry { folder: Some(folder), ..Entry::new(Source::File) });
                }
            }
        }
        let review = is_new || old_grant.is_none_or(|grant| grant != Grant::of(&plugin.manifest));
        self.plugins.insert(id.clone(), plugin);
        self.save()?;
        let tools_changed = tools_before != offered(self);
        Ok(Linked { view: self.view(&id).expect("just linked"), review: review && !self.dev.contains(&id), tools_changed })
    }

    /// Turning a plugin on approves `shown`, what the user was shown, and only if that's still what the
    /// installed manifest asks for. A plugin replaced while the dialog was open isn't approved by mistake.
    pub fn set_enabled(&mut self, id: &str, enabled: bool, shown: Option<Grant>) -> Result<PluginView, String> {
        let plugin = self.plugins.get(id).ok_or_else(|| format!("unknown plugin {id}"))?;
        let grant = Grant::of(&plugin.manifest);
        if enabled && shown.as_ref() != Some(&grant) {
            return Err("This plugin changed since you looked at it. Review it again to turn it on.".into());
        }
        let entry = self.entries.entry(id.to_string()).or_insert_with(|| Entry::new(Source::File));
        entry.enabled = enabled;
        if enabled {
            entry.approved = Some(grant);
        }
        self.approve_companions(enabled.then_some(id));
        self.save()?;
        Ok(self.view(id).expect("known plugin"))
    }

    /// What the plugin was approved for, while that still matches what its manifest asks for.
    pub fn current_grant(&self, id: &str) -> Result<Option<Grant>, String> {
        let plugin = self.plugins.get(id).ok_or_else(|| format!("unknown plugin {id}"))?;
        let grant = Grant::of(&plugin.manifest);
        Ok(self.entries.get(id).and_then(|e| e.approved.clone()).filter(|approved| *approved == grant))
    }

    /// Returns the plugin's secrets, for the caller to delete from the keychain.
    pub fn remove(&mut self, id: &str) -> Result<Option<SecretScope>, String> {
        if self.dev.contains(id) {
            return Err(format!("{id} is loaded from the repo in this dev build"));
        }
        let plugin = self.plugins.remove(id).ok_or_else(|| format!("unknown plugin {id}"))?;
        let entry = self.entries.remove(id);
        // A linked folder is the author's own: only the link goes.
        if entry.as_ref().is_none_or(|e| e.folder.is_none()) {
            fs::remove_dir_all(&plugin.dir).map_err(|e| e.to_string())?;
        }
        let secrets = entry.map(|e| SecretScope { scope: e.scope, names: e.secrets });
        self.save()?;
        Ok(secrets)
    }

    /// Uninstalls the copies of Wings' own plugins that were retired from the repo's `plugins/`. Deleting the folder
    /// there doesn't reach the copies people installed, and with nothing left to update to, an app that can't run them
    /// lists them as needing an update for good. Returns each one's secrets, for the caller to delete, or why it stayed.
    pub fn remove_retired(&mut self) -> Vec<Result<(String, Option<SecretScope>), String>> {
        let retired: Vec<&str> = RETIRED
            .iter()
            .copied()
            .filter(|id| self.official_install(id))
            .collect();
        retired.into_iter().map(|id| self.remove(id).map(|secrets| (id.to_string(), secrets))).collect()
    }

    /// Points the installed copies of plugins that moved into the Wings repo's `plugins/` from a repo of their own at
    /// their new folder, so they update from there as Wings plugins. Installing from the new place instead would start
    /// them over with a new scope, and lose their storage and secrets.
    pub fn adopt_moved_in(&mut self) -> Result<(), String> {
        let mut moved = false;
        for (id, old) in MOVED_IN {
            let Some(entry) = self.entries.get_mut(*id) else { continue };
            if matches!(&entry.source, Source::Github { repo, folder: None } if repo.eq_ignore_ascii_case(old)) {
                entry.source = Source::Github { repo: OFFICIAL_REPO.into(), folder: Some(format!("plugins/{id}")) };
                moved = true;
            }
        }
        if moved { self.save() } else { Ok(()) }
    }

    /// Installs the plugins renamed in the Wings repo (`RENAMED`) under their new id, in place, so they keep what the user
    /// set up: an installed copy from the repo's `plugins/<old id>` becomes `<new id>` from `plugins/<new id>` with its
    /// folder, enabled state, approval, scope and secret names, and a later update brings the new code. The manifest of the
    /// copy gets its new id, so it loads as the new plugin on this start with the access it was approved for. One installed
    /// from a file, a link or somewhere else keeps its id. When the new id is installed already, the old copy is removed
    /// and the new one left as it is.
    pub fn adopt_renamed(&mut self) -> Vec<Result<Renamed, String>> {
        let ours: Vec<_> = RENAMED.iter().copied().filter(|(from, _)| self.official_install(from)).collect();
        ours.into_iter().map(|(from, to)| self.rename(from, to)).collect()
    }

    fn rename(&mut self, from: &'static str, to: &'static str) -> Result<Renamed, String> {
        let (old_dir, new_dir) = (self.root.join(from), self.root.join(to));
        if self.entries.contains_key(to) || self.dev.contains(to) {
            match fs::remove_dir_all(&old_dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("couldn't remove {from}: {e}")),
                _ => {}
            }
            self.plugins.remove(from);
            let entry = self.entries.remove(from).expect("an official install has an entry");
            self.save()?;
            return Ok(Renamed::Dropped { from, old: SecretScope { scope: entry.scope, names: entry.secrets } });
        }
        if old_dir.is_dir() {
            // A folder with the new id and no entry belongs to nobody: an install replaces it the same way.
            let _ = fs::remove_dir_all(&new_dir);
            fs::rename(&old_dir, &new_dir).map_err(|e| format!("couldn't move {from} to {to}: {e}"))?;
            if let Err(e) = set_manifest_id(&new_dir, to) {
                let _ = fs::rename(&new_dir, &old_dir);
                return Err(format!("couldn't rename {from} to {to}: {e}"));
            }
        }
        let mut entry = self.entries.remove(from).expect("an official install has an entry");
        if let Source::Github { folder, .. } = &mut entry.source {
            *folder = Some(format!("plugins/{to}"));
        }
        let moved = Renamed::Moved { from, to, scope: entry.scope.clone(), secrets: entry.secrets.clone() };
        self.plugins.remove(from);
        match loading::load(&new_dir) {
            Ok(plugin) => {
                self.plugins.insert(to.into(), plugin);
            }
            Err(e) => log_line!("[plugins] skipped renamed {to}: {e}"),
        }
        self.entries.insert(to.into(), entry);
        self.save()?;
        Ok(moved)
    }

    /// Links of the companions an official plugin needs that aren't installed: for each `COMPANIONS` pair whose first
    /// is installed from the Wings repo, the second's folder there, unless it's installed, from anywhere, or loaded from
    /// the repo by a dev build.
    pub fn missing_companions(&self) -> Vec<String> {
        COMPANIONS
            .iter()
            .filter(|(parent, child)| self.official_install(parent) && !self.plugins.contains_key(*child))
            .map(|(_, child)| format!("github.com/{OFFICIAL_REPO}/plugins/{child}"))
            .collect()
    }

    /// Installed from the Wings repo's own `plugins/<id>` folder, by an install or an update.
    fn official_install(&self, id: &str) -> bool {
        self.official_folder(id).is_some_and(|folder| folder == format!("plugins/{id}"))
    }

    /// Approves each companion that came from the Wings repo, without asking, when its parent is approved and the
    /// companion asks for nothing the parent's permissions don't already cover. What it adds to Wings (`contributes`)
    /// doesn't need a prompt on its own. A companion that asks for more waits for the usual approval. A new one starts
    /// as on as its parent. `turned_on` is a plugin the user just turned on: its companions turn on with it.
    fn approve_companions(&mut self, turned_on: Option<&str>) {
        for (parent, child) in COMPANIONS {
            let (Some(parent_view), Some(child_plugin)) = (self.view(parent), self.plugins.get(*child)) else { continue };
            if !parent_view.approved || self.dev.contains(*child) || !self.official_install(child) {
                continue;
            }
            let parent_permissions = &self.plugins[*parent].manifest.permissions;
            // A dev build's copy of the parent is as official as an installed one. The child's is already approved and has
            // no install to grant: only an installed child gets a grant.
            let parent_trusted = self.dev.contains(*parent) || self.official_install(parent);
            let covered = permissions::covered_by(&child_plugin.manifest.permissions, parent_permissions);
            if !parent_trusted || !covered {
                continue;
            }
            let grant = Grant::of(&child_plugin.manifest);
            let Some(entry) = self.entries.get_mut(*child) else { continue };
            if entry.approved.as_ref() != Some(&grant) {
                entry.approved = Some(grant);
                entry.enabled = parent_view.enabled;
            } else if turned_on == Some(*parent) {
                entry.enabled = true;
            }
        }
    }

    /// The plugin's current secret scope and the names it stored there.
    pub fn secret_scope(&mut self, id: &str) -> Result<SecretScope, String> {
        let entry = self.entries.entry(id.to_string()).or_insert_with(|| Entry::new(Source::File));
        let scope = SecretScope { scope: entry.scope.clone(), names: entry.secrets.clone() };
        self.save()?;
        Ok(scope)
    }

    /// The scope its storage lives under (see `plugin_storage`), the same one its secrets use, so it's
    /// dropped in the same places. Only writes `plugins.json` when the entry is new.
    pub fn storage_scope(&mut self, id: &str) -> Result<String, String> {
        match self.entries.get(id) {
            Some(entry) => Ok(entry.scope.clone()),
            None => Ok(self.secret_scope(id)?.scope),
        }
    }

    /// The scope `storage_scope` would return, if the plugin already has one. Never writes `plugins.json`, for an app that only
    /// reads another app's state, and a plugin without a scope has stored nothing yet.
    pub fn known_storage_scope(&self, id: &str) -> Option<String> {
        self.entries.get(id).map(|entry| entry.scope.clone())
    }

    /// Records that the plugin stored (or deleted) a keychain secret with this name.
    pub fn note_secret(&mut self, id: &str, name: &str, stored: bool) -> Result<(), String> {
        let entry = self.entries.entry(id.to_string()).or_insert_with(|| Entry::new(Source::File));
        entry.secrets.retain(|n| n != name);
        if stored {
            entry.secrets.push(name.to_string());
        }
        self.save()
    }

    fn save(&self) -> Result<(), String> {
        let json = serde_json::to_string_pretty(&self.entries).map_err(|e| e.to_string())?;
        let tmp = self.state_file.with_extension("json.tmp");
        fs::write(&tmp, json).and_then(|()| fs::rename(&tmp, &self.state_file)).map_err(|e| e.to_string())
    }
}

/// Writes `id` as the id in the manifest of the plugin in `dir`, leaving the rest of it as it is.
fn set_manifest_id(dir: &Path, id: &str) -> Result<(), String> {
    let file = dir.join("wings-plugin.json");
    let mut manifest: serde_json::Value = serde_json::from_str(&fs::read_to_string(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    manifest["id"] = id.into();
    fs::write(&file, serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

/// Whether each folder and file in a package's path is written under the name it has there. On Windows `C:x` would land
/// outside the folder, `.git.` would become `.git`, and `NUL` or `a:b` would be no file at all.
fn names_ok(path: &str, windows: bool) -> bool {
    path.split(['/', '\\']).filter(|name| !matches!(*name, "" | ".")).all(|name| file_name_ok(name, windows))
}

/// Extracts the folder that holds `wings-plugin.json`. Refuses paths that leave the folder and oversized packages.
/// With `folder`, a repo's source zip gives only that folder (`<top>/<folder>/`). A release's
/// `<id>.wings-plugin` has no such folder, so it's read like any package.
fn unpack(bytes: &[u8], into: &Path, folder: Option<&str>) -> Result<(), String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| format!("Not a .wings-plugin file: {e}"))?;
    if zip.len() > MAX_FILES {
        return Err(format!("The package has more than {MAX_FILES} files"));
    }
    let mut base: Option<PathBuf> = None;
    let manifests = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok()?.enclosed_name())
        .filter(|p| p.file_name().is_some_and(|n| n == "wings-plugin.json"))
        .collect::<Vec<_>>();
    if let Some(folder) = folder.map(Path::new) {
        base = manifests
            .iter()
            .filter_map(|p| p.parent())
            .find(|parent| *parent == folder || parent.components().skip(1).eq(folder.components()))
            .map(Path::to_path_buf);
    }
    if base.is_none() {
        for path in manifests.iter().filter(|p| p.components().count() <= 2) {
            let parent = path.parent().map(Path::to_path_buf).unwrap_or_default();
            if base.as_ref().is_none_or(|b| parent.components().count() < b.components().count()) {
                base = Some(parent);
            }
        }
    }
    let base = base.ok_or("No wings-plugin.json at the top of the package")?;
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|e| e.to_string())?;
        let path = file.enclosed_name().ok_or_else(|| format!("Unsafe path in package: {}", file.name()))?;
        let Ok(relative) = path.strip_prefix(&base) else { continue };
        if !names_ok(file.name(), cfg!(windows)) {
            return Err(format!("Unsafe path in package: {}", file.name()));
        }
        // A `.git` folder or file makes its folder a repo whose config runs commands when a plugin's git, az, gh or glab
        // starts there. The disk ignores case, so `.GIT` counts too.
        if relative.components().any(|c| c.as_os_str().eq_ignore_ascii_case(".git")) {
            return Err(format!("The package has a .git folder or file: {}", file.name()));
        }
        if file.is_dir() || relative.as_os_str().is_empty() {
            continue;
        }
        // Count what actually comes out, since the size in the header can lie.
        let mut data = Vec::new();
        (&mut file).take(MAX_BYTES - total + 1).read_to_end(&mut data).map_err(|e| e.to_string())?;
        total += data.len() as u64;
        if total > MAX_BYTES {
            return Err("The package is larger than 50 MB".into());
        }
        let out = into.join(relative);
        if let Some(dir) = out.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        fs::write(&out, data).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The repo from a GitHub URL (https, ssh or `github.com/owner/name`) or from `owner/name` itself. A link to a
/// plugin folder, `github.com/owner/name/plugins/<id>` or `.../tree/<ref>/plugins/<id>`, also names that folder.
pub fn parse_github(input: &str) -> Option<(String, Option<String>)> {
    let s = input.trim().trim_end_matches('/');
    let s = s.strip_prefix("git@github.com:").or_else(|| s.split_once("github.com/").map(|(_, rest)| rest)).unwrap_or(s);
    let mut parts = s.split('/');
    let owner = parts.next()?;
    let name = parts.next()?.trim_end_matches(".git");
    let ok = |p: &str| !matches!(p, "" | "." | "..") && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b));
    let folder = match parts.collect::<Vec<_>>().as_slice() {
        [] | ["tree"] | ["tree", _] | ["releases", ..] => None,
        ["plugins", id] | ["tree", _, "plugins", id] if ok(id) => Some(format!("plugins/{id}")),
        _ => return None,
    };
    (ok(owner) && ok(name)).then(|| (format!("{owner}/{name}"), folder))
}

#[derive(Clone, Deserialize)]
struct Release {
    tag_name: String,
    zipball_url: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Deserialize)]
struct Asset {
    name: String,
    /// The API address. Asked for `application/octet-stream`, it redirects to the file, for private repos too.
    url: String,
}

const API: &str = "https://api.github.com/";
const JSON: &str = "application/vnd.github+json";

/// A sign-in token goes only to GitHub's API, never to an address taken from a response. ureq also drops it
/// when the API redirects to the download.
fn auth_for<'a>(url: &str, token: Option<&'a str>) -> Option<&'a str> {
    token.filter(|_| url.starts_with(API))
}

fn get(url: &str, accept: &str, token: Option<&str>) -> Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    let request = ureq::get(url).header("User-Agent", "Wings").header("Accept", accept);
    match auth_for(url, token) {
        Some(token) => request.header("Authorization", format!("Bearer {token}")).call(),
        None => request.call(),
    }
}

/// Your `gh` sign-in, for every API call: signed in, GitHub allows 5,000 calls an hour instead of 60 for the whole
/// address, and private repos work too. Without one, public repos still do.
fn access() -> Option<String> {
    static TOKEN: Mutex<Token> = Mutex::new(Token { found: None, tried: None });
    TOKEN.lock().unwrap().get(std::time::Instant::now(), gh_token)
}

/// How long a sign-in that wasn't found waits before it's looked for again.
const TOKEN_RETRY: std::time::Duration = std::time::Duration::from_secs(30);

/// The sign-in once found, kept for the run. One that wasn't found is looked for again after `TOKEN_RETRY`: right
/// after the app starts the login shell's PATH can still be missing, so `gh` isn't found, and keeping that answer left
/// every call signed out, on 60 an hour, until Wings quit.
struct Token {
    found: Option<String>,
    tried: Option<std::time::Instant>,
}

impl Token {
    fn get(&mut self, now: std::time::Instant, read: impl FnOnce() -> Option<String>) -> Option<String> {
        if self.found.is_none() && self.tried.is_none_or(|at| now.duration_since(at) >= TOKEN_RETRY) {
            self.tried = Some(now);
            self.found = read();
        }
        self.found.clone()
    }
}

fn gh_token() -> Option<String> {
    let gh = exec::find_program("gh")?;
    let out = exec::quiet(gh).args(["auth", "token", "--hostname", "github.com"]).stdin(std::process::Stdio::null()).output().ok()?;
    let token = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !token.is_empty()).then_some(token)
}

fn github_error(repo: &str, error: ureq::Error) -> String {
    match error {
        ureq::Error::StatusCode(404) => format!(
            "Couldn't find {repo} on GitHub. If it's private, sign in with `gh auth login` as someone who can see it, or install its .wings-plugin file."
        ),
        ureq::Error::StatusCode(403 | 429) => "GitHub's rate limit was hit. Try again in a few minutes.".into(),
        e => format!("Couldn't reach GitHub: {e}"),
    }
}

/// How long a repo's latest release is reused, so checking several plugins from one repo asks GitHub once.
const RELEASE_REUSE: Duration = Duration::from_secs(60);

/// Each repo's latest release (`None`: it has none), and when it was asked for.
type SeenReleases = HashMap<String, (Instant, Option<Release>)>;

fn latest_release(repo: &str, token: Option<&str>) -> Result<Option<Release>, String> {
    static SEEN: Mutex<Option<SeenReleases>> = Mutex::new(None);
    if let Some((at, release)) = SEEN.lock().unwrap().get_or_insert_default().get(repo) {
        if at.elapsed() < RELEASE_REUSE {
            return Ok(release.clone());
        }
    }
    let release = fetch_release(repo, token)?;
    SEEN.lock().unwrap().get_or_insert_default().insert(repo.to_string(), (Instant::now(), release.clone()));
    Ok(release)
}

fn fetch_release(repo: &str, token: Option<&str>) -> Result<Option<Release>, String> {
    match get(&format!("{API}repos/{repo}/releases/latest"), JSON, token) {
        Ok(mut response) => {
            let text = response.body_mut().read_to_string().map_err(|e| e.to_string())?;
            serde_json::from_str(&text).map(Some).map_err(|e| e.to_string())
        }
        // No releases yet, which is fine: the default branch is installed instead.
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(github_error(repo, e)),
    }
}

/// What to download for a plugin: an address and what to ask for.
#[derive(Debug)]
struct Pick {
    url: String,
    accept: &'static str,
}

/// The newest release's `.wings-plugin` file, or its source zip, or the default branch when there's no release.
/// A folder in a repo of several plugins always comes from the default branch, so pushing a plugin's new
/// version ships it without a release of the whole repo.
fn pick(repo: &str, folder: Option<&str>, release: Option<Release>) -> Result<Pick, String> {
    let branch = || Pick { url: format!("{API}repos/{repo}/zipball"), accept: JSON };
    let (None, Some(release)) = (folder, release) else { return Ok(branch()) };
    let mut packages = release.assets.into_iter().filter(|a| a.name.ends_with(".wings-plugin"));
    match (packages.next(), packages.next()) {
        (Some(_), Some(_)) => Err(format!("{repo} has several plugins. Link the one you want, like github.com/{repo}/plugins/<id>")),
        (Some(a), None) => Ok(Pick { url: a.url, accept: "application/octet-stream" }),
        (None, _) => Ok(Pick { url: release.zipball_url, accept: JSON }),
    }
}

/// Packages are read whole, so a huge file is refused before it's loaded.
pub const PACKAGE_LIMIT: u64 = MAX_BYTES;

/// A `.wings-plugin` file's bytes, for `Store::install` with `Source::File`. One over 50 MB is refused unread.
pub fn read_package(path: &Path) -> Result<Vec<u8>, String> {
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > PACKAGE_LIMIT {
        return Err("The package is larger than 50 MB".into());
    }
    fs::read(path).map_err(|e| e.to_string())
}

/// The package a GitHub link names, downloaded, and the source to install it as.
pub fn fetch_github(link: &str) -> Result<(Vec<u8>, Source), String> {
    let (repo, folder) =
        parse_github(link).ok_or("That isn't a GitHub repo link, like github.com/owner/name or github.com/owner/name/plugins/<id>")?;
    let bytes = download_github(&repo, folder.as_deref())?;
    Ok((bytes, Source::Github { repo, folder }))
}

/// Where an update of a plugin installed from `source` comes from: only GitHub plugins update.
pub fn update_source(source: Option<Source>) -> Result<(String, Option<String>), String> {
    match source {
        Some(Source::Github { repo, folder }) => Ok((repo, folder)),
        _ => Err("Only plugins installed from GitHub can update. Install the new .wings-plugin file instead.".into()),
    }
}

/// The newer version of a plugin at `installed`, if `latest` is one, as the desktop's `newerVersion` says.
pub fn newer_version(installed: &str, latest: Option<&str>) -> Option<String> {
    latest.filter(|latest| !latest.is_empty() && *latest != installed.trim_start_matches('v')).map(str::to_string)
}

pub fn download_github(repo: &str, folder: Option<&str>) -> Result<Vec<u8>, String> {
    let token = access();
    // A folder never uses the release, so it doesn't ask for it.
    let release = if folder.is_some() { None } else { latest_release(repo, token.as_deref())? };
    let Pick { url, accept } = pick(repo, folder, release)?;
    let mut response = get(&url, accept, token.as_deref()).map_err(|e| github_error(repo, e))?;
    response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(|e| e.to_string())
}

/// A plugin's newest version, without a leading `v`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Latest {
    pub version: String,
    /// The Wings it needs, when that is newer than this one: it can't be installed before Wings is updated.
    pub needs_wings: Option<String>,
}

/// The version an update would install. For a repo that's the newest release's tag. A folder in a repo of several plugins
/// has its own version, in its manifest on the default branch.
pub fn latest_version(repo: &str, folder: Option<&str>) -> Result<Option<Latest>, String> {
    let token = access();
    let Some(folder) = folder else {
        let release = latest_release(repo, token.as_deref())?;
        return Ok(release.map(|r| Latest { version: r.tag_name.trim_start_matches('v').to_string(), needs_wings: None }));
    };
    let mut response = get(&manifest_url(repo, folder), "application/vnd.github.raw+json", token.as_deref()).map_err(|e| github_error(repo, e))?;
    let text = response.body_mut().with_config().limit(1024 * 1024).read_to_string().map_err(|e| e.to_string())?;
    Ok(manifest_latest(&text))
}

/// The repo whose `plugins/` folder Settings offers to install from.
const OFFICIAL_REPO: &str = "josippapez/Wings";

/// Whether `repo` (`owner/name`) is Wings' own repo, where the official plugins live.
pub fn is_official_repo(repo: &str) -> bool {
    repo.eq_ignore_ascii_case(OFFICIAL_REPO)
}
/// Wings' own plugins that come with another: each pair is the plugin and the one it needs, which is installed beside it
/// from the same repo and approved with it when it asks for nothing the first doesn't (`approve_companions`).
const COMPANIONS: &[(&str, &str)] = &[("chat", "claude-code")];

/// The ids of the plugins installed with `parent`.
pub fn companions_of(parent: &str) -> impl Iterator<Item = &'static str> + '_ {
    COMPANIONS.iter().filter(move |(first, _)| *first == parent).map(|(_, child)| *child)
}

/// The plugin `child` is installed with, if it's a companion.
pub fn parent_of(child: &str) -> Option<&'static str> {
    COMPANIONS.iter().find(|(_, second)| *second == child).map(|(first, _)| *first)
}

/// Wings' own plugins that are no longer in the repo: Notes became the Project page.
const RETIRED: &[&str] = &["notes"];
/// Wings' own plugins whose id changed: each one's old id and new id. The new one's folder in the repo's `plugins/` is
/// named after it. `adopt_renamed` moves an installed copy over, with its data. Can go once everyone has updated past
/// the release that renamed `claude-chat` to `chat`: the entry in `RENAMED`, `Store::adopt_renamed`, `Storage::rename`'s
/// call, the id lists in `saved::rename_plugins`, and the web profile's and job claim's use of `renamed_from`.
const RENAMED: &[(&str, &str)] = &[("claude-chat", "chat")];

/// The id an official plugin was installed under before it was renamed to `id`.
pub fn renamed_from(id: &str) -> Option<&'static str> {
    RENAMED.iter().find(|(_, to)| *to == id).map(|(from, _)| *from)
}

/// The id an official plugin installed as `id` is called now, if it was renamed.
pub fn renamed_to(id: &str) -> Option<&'static str> {
    RENAMED.iter().find(|(from, _)| *from == id).map(|(_, to)| *to)
}

/// What `Store::adopt_renamed` did with a plugin that has a new id.
#[derive(Debug)]
pub enum Renamed {
    /// Installed as `to` now, with its approval, enabled state and scope as they were. What is stored under the id
    /// (its storage, its keychain secrets named in `secrets`) is for the caller to move.
    Moved { from: &'static str, to: &'static str, scope: String, secrets: Vec<String> },
    /// `to` was installed already, so the old copy is gone. Its data is for the caller to delete.
    Dropped { from: &'static str, old: SecretScope },
}
/// Wings' own plugins that started in a repo of their own: each one's id and that repo.
const MOVED_IN: &[(&str, &str)] = &[("claude-accounts", "josippapez/wings-claude-accounts")];

/// A plugin in the official repo, as Settings offers it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Available {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    /// What the GitHub install takes.
    pub link: String,
}

/// Every plugin in the official repo's `plugins/` folder that runs on this Wings, from the default branch.
pub fn available() -> Result<Vec<Available>, String> {
    let token = access();
    available_with(|url, accept| match get(url, accept, token.as_deref()) {
        Ok(mut response) => response.body_mut().with_config().limit(1024 * 1024).read_to_string().map(Some).map_err(|e| e.to_string()),
        Err(ureq::Error::StatusCode(404)) => Ok(None),
        Err(e) => Err(github_error(OFFICIAL_REPO, e)),
    })
}

/// `available`, reading each address's text with `fetch` (`None`: GitHub has nothing there). The manifests are asked
/// for all at once, so the list takes two round trips to GitHub rather than one per plugin.
fn available_with(fetch: impl Fn(&str, &str) -> Result<Option<String>, String> + Sync) -> Result<Vec<Available>, String> {
    #[derive(Deserialize)]
    struct Item {
        name: String,
        #[serde(rename = "type")]
        kind: String,
    }
    let listing = fetch(&format!("{API}repos/{OFFICIAL_REPO}/contents/plugins"), JSON)?.ok_or_else(|| github_error(OFFICIAL_REPO, ureq::Error::StatusCode(404)))?;
    let items: Vec<Item> = serde_json::from_str(&listing).map_err(|e| e.to_string())?;
    let folders: Vec<String> = items.into_iter().filter(|i| i.kind == "dir").map(|item| format!("plugins/{}", item.name)).collect();
    let manifests = std::thread::scope(|scope| {
        let fetch = &fetch;
        let asked: Vec<_> =
            folders.iter().map(|folder| scope.spawn(move || fetch(&manifest_url(OFFICIAL_REPO, folder), "application/vnd.github.raw+json"))).collect();
        asked.into_iter().map(|manifest| manifest.join().unwrap()).collect::<Vec<_>>()
    });
    let mut list = Vec::new();
    for (folder, text) in folders.iter().zip(manifests) {
        // A folder with no manifest isn't a plugin, like a library some plugins share. Any other failure fails the list,
        // so it's never shown with plugins silently missing.
        if let Some(text) = text? {
            list.extend(available_from(folder, &text).filter(|plugin| offered_on(&plugin.id, cfg!(windows))));
        }
    }
    Ok(list)
}

/// Whether an official plugin is offered on this system. These can't do their work on Windows yet: the app has no browser
/// and lists no ports there, and `disk` and `share` run programs only a Mac has.
fn offered_on(id: &str, windows: bool) -> bool {
    !windows || !["browser", "dev-servers", "disk", "share"].contains(&id)
}

fn available_from(folder: &str, manifest_text: &str) -> Option<Available> {
    // One this Wings is too old for can't be installed, so it isn't listed.
    let version = manifest_latest(manifest_text).filter(|latest| latest.needs_wings.is_none())?.version;
    let manifest: serde_json::Value = serde_json::from_str(manifest_text).ok()?;
    let text = |key: &str| manifest[key].as_str().unwrap_or_default().to_string();
    Some(Available {
        id: manifest["id"].as_str()?.to_string(),
        name: text("name"),
        description: text("description"),
        version,
        link: format!("github.com/{OFFICIAL_REPO}/{folder}"),
    })
}

fn manifest_url(repo: &str, folder: &str) -> String {
    format!("{API}repos/{repo}/contents/{folder}/wings-plugin.json")
}

fn manifest_latest(text: &str) -> Option<Latest> {
    let manifest: serde_json::Value = serde_json::from_str(text).ok()?;
    let needs_wings = match manifest["minWingsVersion"].as_str() {
        Some(min) if !loading::runs_on_this_wings(min).ok()? => Some(min.trim_start_matches('v').to_string()),
        _ => None,
    };
    Some(Latest { version: manifest["version"].as_str()?.trim_start_matches('v').to_string(), needs_wings })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Each manifest answers only once all three are asked for, or gives up after a while: one by one, the list fails.
    #[test]
    fn the_catalogue_asks_for_every_manifest_at_once() {
        let waiting = Mutex::new(0);
        let arrived = std::sync::Condvar::new();
        let list = available_with(|url, _| {
            if url.ends_with("/contents/plugins") {
                return Ok(Some(r#"[{"name":"a","type":"dir"},{"name":"b","type":"dir"},{"name":"README.md","type":"file"},{"name":"c","type":"dir"}]"#.into()));
            }
            let mut count = waiting.lock().unwrap();
            *count += 1;
            arrived.notify_all();
            let (count, timeout) = arrived.wait_timeout_while(count, Duration::from_secs(2), |count| *count < 3).unwrap();
            drop(count);
            if timeout.timed_out() {
                return Err(format!("{url} was asked for alone"));
            }
            let id = url.trim_end_matches("/wings-plugin.json").rsplit('/').next().unwrap();
            Ok(Some(serde_json::json!({ "id": id, "name": id, "version": "1.0.0" }).to_string()))
        })
        .unwrap();
        assert_eq!(list.iter().map(|plugin| plugin.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    /// `shared` has no manifest, as a library the plugins share. A manifest GitHub won't give fails the whole list.
    #[test]
    fn a_folder_without_a_manifest_is_left_out_of_the_catalogue() {
        let catalogue = |refused: &'static str| {
            available_with(move |url, _| {
                if url.ends_with("/contents/plugins") {
                    return Ok(Some(r#"[{"name":"a","type":"dir"},{"name":"shared","type":"dir"},{"name":"b","type":"dir"}]"#.into()));
                }
                let id = url.trim_end_matches("/wings-plugin.json").rsplit('/').next().unwrap();
                match id {
                    "shared" => Ok(None),
                    _ if id == refused => Err("GitHub's rate limit was hit.".into()),
                    _ => Ok(Some(serde_json::json!({ "id": id, "name": id, "version": "1.0.0" }).to_string())),
                }
            })
        };
        assert_eq!(catalogue("").unwrap().iter().map(|plugin| plugin.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(catalogue("b"), Err("GitHub's rate limit was hit.".into()));
    }

    #[test]
    fn windows_is_not_offered_a_plugin_that_cannot_work_there() {
        assert!(!offered_on("browser", true) && offered_on("browser", false));
        assert!(offered_on("chat", true) && offered_on("chat", false));
    }

    #[test]
    fn a_github_token_only_goes_to_the_api() {
        assert_eq!(auth_for("https://api.github.com/repos/o/r/zipball", Some("t")), Some("t"));
        for url in
            ["https://codeload.github.com/o/r/zip", "https://api.github.com.evil.dev/x", "http://api.github.com/x", "https://evil.dev/?https://api.github.com/"]
        {
            assert_eq!(auth_for(url, Some("t")), None, "{url}");
        }
    }

    fn package(files: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, body) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn manifest(id: &str, exec: &[&str]) -> String {
        serde_json::json!({ "id": id, "name": id, "version": "1.0.0", "api": 1, "main": "main.js", "permissions": { "exec": exec } }).to_string()
    }

    fn manifest_with_tools(id: &str, tools: &[&str]) -> String {
        let tools: Vec<_> = tools.iter().map(|t| serde_json::json!({ "name": t })).collect();
        serde_json::json!({ "id": id, "name": id, "version": "1.0.0", "api": 1, "main": "main.js", "contributes": { "mcpTools": tools } }).to_string()
    }

    fn store() -> (Store, PathBuf) {
        // new_scope adds a counter: tests started in the same nanosecond would share a folder.
        let dir = std::env::temp_dir().join(format!("wings-store-{}-{}", std::process::id(), new_scope()));
        fs::create_dir_all(&dir).unwrap();
        (Store::load(dir.join("plugins"), dir.join("plugins.json"), None), dir)
    }

    #[test]
    fn a_dev_plugin_whose_manifest_says_it_starts_off_waits_to_be_turned_on() {
        let dir = std::env::temp_dir().join(format!("wings-store-dev-{}-{}", std::process::id(), new_scope()));
        for (id, starts_off) in [("browser", true), ("hud", false)] {
            let folder = dir.join("dev").join(id);
            fs::create_dir_all(&folder).unwrap();
            let mut m = serde_json::json!({ "id": id, "name": id, "version": "1.0.0", "api": 1, "main": "main.js" });
            if starts_off {
                m["startsOff"] = serde_json::json!(true);
            }
            fs::write(folder.join("wings-plugin.json"), m.to_string()).unwrap();
            fs::write(folder.join("main.js"), "").unwrap();
        }
        let mut s = Store::load(dir.join("plugins"), dir.join("plugins.json"), Some(&dir.join("dev")));
        assert!(s.active("hud").is_some(), "Wings' own plugins start on in a dev build");
        assert!(s.active("browser").is_none(), "but not one that says it starts off");
        let shown = Grant::of(&s.plugins["browser"].manifest);
        s.set_enabled("browser", true, Some(shown)).unwrap();
        assert!(s.active("browser").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_retired_wings_plugin_is_uninstalled_but_one_with_its_id_from_elsewhere_stays() {
        let (mut s, dir) = store();
        let pkg = || package(&[("wings-plugin.json", &manifest("notes", &[])), ("main.js", "")]);
        s.install(&pkg(), Source::Github { repo: "josippapez/Wings".into(), folder: Some("plugins/notes".into()) }, None).unwrap();
        let removed = s.remove_retired();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].as_ref().unwrap().0, "notes");
        assert!(s.source("notes").is_none() && !dir.join("plugins/notes").exists());
        s.install(&pkg(), Source::Github { repo: "someone/notes".into(), folder: None }, None).unwrap();
        assert!(s.remove_retired().is_empty());
        assert!(s.source("notes").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn the_chat_installed_as_claude_chat_becomes_chat_with_its_scope_secrets_and_approval() {
        let (mut s, dir) = store();
        let parent = parent_package("claude-chat", &["claude [-p]"]);
        s.install(&parent, official("claude-chat"), None).unwrap();
        s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({})), official("claude-code"), Some("claude-code")).unwrap();
        for id in ["claude-chat", "claude-code"] {
            s.set_enabled(id, true, Some(Grant::of(&s.plugins[id].manifest))).unwrap();
        }
        s.note_secret("claude-chat", "token", true).unwrap();
        let scope = s.storage_scope("claude-chat").unwrap();

        let done = s.adopt_renamed();
        assert_eq!(done.len(), 1);
        match done[0].as_ref().unwrap() {
            Renamed::Moved { from, to, scope: moved, secrets } => assert_eq!((*from, *to, moved, secrets), ("claude-chat", "chat", &scope, &vec!["token".to_string()])),
            other => panic!("{other:?}"),
        }
        let check = |s: &Store| {
            assert!(s.source("claude-chat").is_none() && s.dir("claude-chat").is_none(), "no claude-chat left");
            assert_eq!(s.source("chat"), Some(official("chat")));
            assert!(s.active("chat").is_some(), "on and approved, with no new prompt");
            assert_eq!(s.known_storage_scope("chat"), Some(scope.clone()));
            assert_eq!(s.entries["chat"].secrets, ["token"]);
            assert!(s.is_builtin("chat"));
        };
        check(&s);
        assert!(!dir.join("plugins/claude-chat").exists() && dir.join("plugins/chat").is_dir());
        check(&Store::load(dir.join("plugins"), dir.join("plugins.json"), None));
        // Its companion still counts as its companion, and isn't asked for again.
        assert!(s.missing_companions().is_empty());
        assert!(s.active("claude-code").is_some());
        // The next update from the new folder is an update of the same install.
        s.install(&parent_package("chat", &["claude [-p]"]), official("chat"), Some("chat")).unwrap();
        assert_eq!((s.known_storage_scope("chat"), s.entries["chat"].secrets.clone()), (Some(scope), vec!["token".to_string()]));
        assert!(s.adopt_renamed().is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn with_chat_installed_too_the_old_claude_chat_is_removed_and_chat_is_left_as_it_was() {
        let (mut s, dir) = store();
        let pkg = |id: &str| package(&[("wings-plugin.json", &manifest(id, &[])), ("main.js", "")]);
        s.install(&pkg("claude-chat"), official("claude-chat"), None).unwrap();
        s.install(&pkg("chat"), official("chat"), None).unwrap();
        s.set_enabled("chat", true, Some(Grant::of(&s.plugins["chat"].manifest))).unwrap();
        s.note_secret("claude-chat", "old", true).unwrap();
        s.note_secret("chat", "new", true).unwrap();
        let (old_scope, scope) = (s.storage_scope("claude-chat").unwrap(), s.storage_scope("chat").unwrap());
        let done = s.adopt_renamed();
        match done[0].as_ref().unwrap() {
            Renamed::Dropped { from, old } => assert_eq!((*from, &old.scope, &old.names), ("claude-chat", &old_scope, &vec!["old".to_string()])),
            other => panic!("{other:?}"),
        }
        assert!(s.source("claude-chat").is_none() && !dir.join("plugins/claude-chat").exists());
        assert!(s.active("chat").is_some());
        assert_eq!((s.known_storage_scope("chat"), s.entries["chat"].secrets.clone()), (Some(scope), vec!["new".to_string()]));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_claude_chat_from_a_file_or_another_repo_keeps_its_id() {
        let (mut s, dir) = store();
        let pkg = || package(&[("wings-plugin.json", &manifest("claude-chat", &[])), ("main.js", "")]);
        s.install(&pkg(), Source::File, None).unwrap();
        assert!(s.adopt_renamed().is_empty() && s.source("claude-chat").is_some() && s.source("chat").is_none());
        s.install(&pkg(), Source::Github { repo: "someone/claude-chat".into(), folder: None }, None).unwrap();
        assert!(s.adopt_renamed().is_empty() && s.source("claude-chat").is_some() && s.source("chat").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plugin_moved_into_the_wings_repo_updates_from_there_and_keeps_its_scope() {
        let (mut s, dir) = store();
        let pkg = || package(&[("wings-plugin.json", &manifest("claude-accounts", &[])), ("main.js", "")]);
        let old = Source::Github { repo: "josippapez/wings-claude-accounts".into(), folder: None };
        s.install(&pkg(), old, None).unwrap();
        let scope = s.secret_scope("claude-accounts").unwrap().scope;
        s.adopt_moved_in().unwrap();
        let new = Source::Github { repo: "josippapez/Wings".into(), folder: Some("plugins/claude-accounts".into()) };
        assert_eq!(s.source("claude-accounts"), Some(new.clone()));
        assert_eq!(s.secret_scope("claude-accounts").unwrap().scope, scope);
        let loaded = Store::load(dir.join("plugins"), dir.join("plugins.json"), None);
        assert!(loaded.is_builtin("claude-accounts"), "saved");
        // One with its id from another repo stays where it came from.
        let elsewhere = Source::Github { repo: "someone/claude-accounts".into(), folder: None };
        s.install(&pkg(), elsewhere.clone(), None).unwrap();
        s.adopt_moved_in().unwrap();
        assert_eq!(s.source("claude-accounts"), Some(elsewhere));
        let _ = fs::remove_dir_all(dir);
    }

    /// A plugin that may run `processes` and ask for `extra` besides.
    fn child_package(id: &str, processes: &[&str], extra: serde_json::Value) -> Vec<u8> {
        let mut m = serde_json::json!({ "id": id, "name": id, "version": "1.0.0", "api": 1, "main": "main.js", "permissions": { "processes": processes } });
        m["permissions"].as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        package(&[("wings-plugin.json", &m.to_string()), ("main.js", "")])
    }

    /// The parent of a companion, which holds the permissions of `processes` and nothing more.
    fn parent_package(id: &str, processes: &[&str]) -> Vec<u8> {
        child_package(id, processes, serde_json::json!({}))
    }

    fn official(id: &str) -> Source {
        Source::Github { repo: OFFICIAL_REPO.into(), folder: Some(format!("plugins/{id}")) }
    }

    #[test]
    fn the_companion_of_an_official_plugin_is_wanted_until_installed_and_approved_with_it_when_covered() {
        let (mut s, dir) = store();
        assert!(s.missing_companions().is_empty(), "no parent, nothing to bring");
        s.install(&parent_package("chat", &["claude [-p]", "claude edit-hook []"]), official("chat"), None).unwrap();
        assert_eq!(s.missing_companions(), ["github.com/josippapez/Wings/plugins/claude-code"]);

        // The parent isn't approved yet: the companion installs but waits, like any plugin.
        let child = s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({})), official("claude-code"), Some("claude-code")).unwrap().0;
        assert!(s.missing_companions().is_empty());
        assert!(!child.approved && !child.enabled);

        // Turning the parent on approves and turns on the companion, with no prompt of its own.
        s.set_enabled("chat", true, Some(Grant::of(&s.plugins["chat"].manifest))).unwrap();
        assert!(s.active("claude-code").is_some());

        // An update of the companion that asks for no more stays approved, even after a restart.
        s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({ "notify": false })), official("claude-code"), Some("claude-code")).unwrap();
        assert!(Store::load(dir.join("plugins"), dir.join("plugins.json"), None).active("claude-code").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_companion_installed_after_an_approved_parent_is_on_at_once() {
        let (mut s, dir) = store();
        s.install(&parent_package("chat", &["claude [-p]"]), official("chat"), None).unwrap();
        s.set_enabled("chat", true, Some(Grant::of(&s.plugins["chat"].manifest))).unwrap();
        let child = s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({})), official("claude-code"), None).unwrap().0;
        assert!(child.approved && child.enabled);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_companion_that_asks_for_more_than_its_parent_or_comes_from_elsewhere_still_asks() {
        let (mut s, dir) = store();
        s.install(&parent_package("chat", &["claude [-p]"]), official("chat"), None).unwrap();
        s.set_enabled("chat", true, Some(Grant::of(&s.plugins["chat"].manifest))).unwrap();
        let more = s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({ "diskUsage": true })), official("claude-code"), None).unwrap().0;
        assert!(!more.approved && !more.enabled, "an extra permission");
        let elsewhere = Source::Github { repo: "someone/Wings".into(), folder: Some("plugins/claude-code".into()) };
        let fork = s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({})), elsewhere, None).unwrap().0;
        assert!(!fork.approved, "not from the Wings repo");
        let file = s.install(&child_package("claude-code", &["claude [-p]"], serde_json::json!({})), Source::File, None).unwrap().0;
        assert!(!file.approved, "a file");
        // A parent from elsewhere brings nothing.
        let (mut s, dir2) = store();
        s.install(&parent_package("chat", &["claude [-p]"]), Source::File, None).unwrap();
        assert!(s.missing_companions().is_empty());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(dir2);
    }

    #[test]
    fn only_a_plugin_from_the_wings_repo_plugins_folder_is_builtin() {
        let (mut s, dir) = store();
        let pkg = |id: &str| package(&[("wings-plugin.json", &manifest(id, &[])), ("main.js", "")]);
        s.install(&pkg("ours"), Source::Github { repo: "josippapez/Wings".into(), folder: Some("plugins/ours".into()) }, None).unwrap();
        s.install(&pkg("fork"), Source::Github { repo: "someone/Wings".into(), folder: Some("plugins/fork".into()) }, None).unwrap();
        s.install(&pkg("file"), Source::File, None).unwrap();
        assert!(s.is_builtin("ours"));
        assert!(!s.is_builtin("fork") && !s.is_builtin("file") && !s.is_builtin("missing"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn installs_off_and_needs_approval_again_when_permissions_grow() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let v1 = s.install(&package(&[("wings-plugin.json", &manifest("demo", &["git status"])), ("main.js", "")]), repo(), None).unwrap().0;
        assert!(!v1.enabled && !v1.approved && s.active("demo").is_none());
        let stale = Grant::of(&s.plugins["demo"].manifest);
        assert!(s.set_enabled("demo", true, None).is_err());
        assert!(s.set_enabled("demo", true, Some(stale.clone())).unwrap().approved && s.active("demo").is_some());

        // Same repo, same permissions: stays on. More permissions: off until approved again.
        s.install(&package(&[("wings-plugin.json", &manifest("demo", &["git status"])), ("main.js", "")]), repo(), Some("demo")).unwrap();
        assert!(s.active("demo").is_some());
        let v2 = s.install(&package(&[("wings-plugin.json", &manifest("demo", &["git status", "gh api"])), ("main.js", "")]), repo(), Some("demo")).unwrap().0;
        assert!(!v2.enabled && !v2.approved && s.active("demo").is_none());
        // What the dialog showed before the update doesn't approve the new permissions.
        assert!(s.set_enabled("demo", true, Some(stale)).unwrap_err().contains("changed since"));

        // A file or another repo with the same id doesn't inherit the approval.
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let same = |s: &mut Store, source| {
            s.install(&package(&[("wings-plugin.json", &manifest("demo", &["git status", "gh api"])), ("main.js", "")]), source, None).unwrap().0
        };
        assert!(!same(&mut s, Source::File).approved);
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        assert!(!same(&mut s, Source::Github { repo: "someone/else".into(), folder: None }).approved);

        // An update that turns out to be another plugin is refused.
        let other = package(&[("wings-plugin.json", &manifest("other", &[])), ("main.js", "")]);
        assert!(s.install(&other, repo(), Some("demo")).unwrap_err().contains("different plugin"));
        assert!(s.view("other").is_none());

        // State survives a restart.
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let again = Store::load(dir.join("plugins"), dir.join("plugins.json"), None);
        assert!(again.active("demo").is_some());
        s.remove("demo").unwrap();
        assert!(s.view("demo").is_none() && !dir.join("plugins/demo").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn secrets_stay_with_the_same_repo_and_go_with_a_newcomer() {
        let (mut s, dir) = store();
        let pkg = || package(&[("wings-plugin.json", &manifest("demo", &[])), ("main.js", "")]);
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        s.install(&pkg(), repo(), None).unwrap();
        s.note_secret("demo", "token", true).unwrap();
        let first = s.secret_scope("demo").unwrap().scope;
        assert!(s.install(&pkg(), repo(), Some("demo")).unwrap().1.is_none());
        assert_eq!(s.secret_scope("demo").unwrap().scope, first);
        let dropped = s.install(&pkg(), Source::File, None).unwrap().1.unwrap();
        assert_eq!((dropped.scope.as_str(), dropped.names.as_slice()), (first.as_str(), ["token".to_string()].as_slice()));
        // The newcomer gets its own scope and no recorded secrets.
        let fresh = s.secret_scope("demo").unwrap();
        assert!(fresh.scope != first && fresh.names.is_empty());
        s.note_secret("demo", "token", true).unwrap();
        assert_eq!(s.remove("demo").unwrap().unwrap().names, ["token"]);
        let _ = fs::remove_dir_all(dir);
    }

    /// The same steps as `install` and `remove_plugin` in lib.rs.
    #[test]
    fn storage_stays_with_the_same_repo_and_goes_with_a_newcomer_or_a_remove() {
        let (mut s, dir) = store();
        let storage = wings_plugin_storage::Storage::new(dir.join("plugin-storage"));
        let pkg = || package(&[("wings-plugin.json", &manifest("demo", &[])), ("main.js", "")]);
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let value = serde_json::json!({ "tasks": ["private"] });
        let install = |s: &mut Store, source| {
            if let Some(old) = s.install(&pkg(), source, None).unwrap().1 {
                storage.remove("demo", &old.scope).unwrap();
            }
        };

        install(&mut s, repo());
        let first = s.storage_scope("demo").unwrap();
        assert_eq!(first, s.secret_scope("demo").unwrap().scope);
        storage.set("demo", &first, "history", value.clone()).unwrap();
        install(&mut s, repo());
        assert_eq!(storage.get("demo", &s.storage_scope("demo").unwrap(), "history").unwrap(), Some(value.clone()));

        // A file with the same id starts empty, and the old data is gone from disk.
        install(&mut s, Source::File);
        let fresh = s.storage_scope("demo").unwrap();
        assert!(fresh != first && storage.keys("demo", &fresh).unwrap().is_empty());
        assert!(!dir.join(format!("plugin-storage/demo.{first}")).exists());

        storage.set("demo", &fresh, "history", value).unwrap();
        let old = s.remove("demo").unwrap().unwrap();
        storage.remove("demo", &old.scope).unwrap();
        assert_eq!(fs::read_dir(dir.join("plugin-storage")).unwrap().count(), 0);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn adding_mcp_tools_needs_approval_again() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        s.install(&package(&[("wings-plugin.json", &manifest_with_tools("demo", &[])), ("main.js", "")]), repo(), None).unwrap();
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let v2 = s.install(&package(&[("wings-plugin.json", &manifest_with_tools("demo", &["get_status"])), ("main.js", "")]), repo(), Some("demo")).unwrap().0;
        assert!(!v2.approved && s.active("demo").is_none());
        assert!(s.install(&package(&[("wings-plugin.json", &manifest_with_tools("demo", &["Bad Name"])), ("main.js", "")]), repo(), None).is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn asking_for_panes_or_notifications_needs_approval_again() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let with = |permissions: serde_json::Value| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js", "permissions": permissions });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", "")])
        };
        s.install(&with(serde_json::json!({})), repo(), None).unwrap();
        // Plain shells only (`[]`) is still more than no panes at all.
        for permissions in
            [serde_json::json!({ "panes": [] }), serde_json::json!({ "panes": ["lazygit"] }), serde_json::json!({ "panes": ["lazygit"], "notify": true })]
        {
            s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
            let next = s.install(&with(permissions.clone()), repo(), Some("demo")).unwrap().0;
            assert!(!next.approved && s.active("demo").is_none(), "{permissions}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn calling_a_server_on_this_computer_needs_approval_again() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let with = |fetch: serde_json::Value| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js", "permissions": { "fetch": fetch } });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", "")])
        };
        s.install(&with(serde_json::json!(["https://api.example.com/"])), repo(), None).unwrap();
        // Another port is another server.
        for fetch in [serde_json::json!(["https://api.example.com/", "http://127.0.0.1:4096/"]), serde_json::json!(["https://api.example.com/", "http://127.0.0.1:4097/"])]
        {
            s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
            let next = s.install(&with(fetch.clone()), repo(), Some("demo")).unwrap().0;
            assert!(!next.approved && s.active("demo").is_none(), "{fetch}");
        }
        // An entry for this computer without a port doesn't install at all.
        assert!(s.install(&with(serde_json::json!(["http://127.0.0.1/"])), repo(), Some("demo")).unwrap_err().contains("fetch entry"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn adding_a_settings_page_needs_approval_again() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let with = |contributes: serde_json::Value| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js", "contributes": contributes });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", ""), ("settings.html", "")])
        };
        s.install(&with(serde_json::json!({})), repo(), None).unwrap();
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let v2 = s.install(&with(serde_json::json!({ "settings": { "page": "settings.html" } })), repo(), Some("demo")).unwrap().0;
        assert!(!v2.approved && s.active("demo").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn splitting_a_settings_page_into_pages_needs_no_new_approval() {
        let (mut s, dir) = store();
        let repo = || Source::Github { repo: "owner/demo".into(), folder: None };
        let with = |settings: serde_json::Value| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js",
                "contributes": { "settings": settings } });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", ""), ("settings.html", "")])
        };
        s.install(&with(serde_json::json!({ "page": "settings.html" })), repo(), None).unwrap();
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let pages = serde_json::json!({ "page": "settings.html", "pages": [{ "id": "a", "title": "A" }] });
        let v2 = s.install(&with(pages), repo(), Some("demo")).unwrap().0;
        assert!(v2.approved && s.active("demo").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn panels_need_an_https_url_and_a_known_icon() {
        let (mut s, dir) = store();
        let with_panel = |icon: &str, url: &str| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js",
                "contributes": { "panels": [{ "id": "tracker", "title": "Tracker", "icon": icon, "url": url }] } });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", "")])
        };
        assert!(s.install(&with_panel("clock", "https://example.com/"), Source::File, None).is_ok());
        assert!(s.install(&with_panel("clock", "http://example.com/"), Source::File, None).unwrap_err().contains("https"));
        assert!(s.install(&with_panel("rocket", "https://example.com/"), Source::File, None).unwrap_err().contains("icon"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn views_open_in_known_places_with_their_own_ids() {
        let (mut s, dir) = store();
        let with = |contributes: serde_json::Value| {
            let m = serde_json::json!({ "id": "demo", "name": "demo", "version": "1.0.0", "api": 1, "main": "main.js", "contributes": contributes });
            package(&[("wings-plugin.json", &m.to_string()), ("main.js", ""), ("page.html", "<p>board</p>")])
        };
        let view = |opens: serde_json::Value| serde_json::json!({ "views": [{ "id": "board", "title": "Board", "icon": "list", "page": "page.html", "opens": opens }] });
        let installed = s.install(&with(view(serde_json::json!(["modal", "window"]))), Source::File, None).unwrap().0;
        assert_eq!(installed.manifest.contributes.views[0].opens, ["modal", "window"]);
        let tab = s.install(&with(view(serde_json::json!(["tab", "sidebar"]))), Source::File, None).unwrap().0;
        assert_eq!(tab.manifest.contributes.views[0].opens, ["tab", "sidebar"]);
        // Without `opens` a view is a sidebar, like an entry in `sidebars`.
        let plain = serde_json::json!({ "views": [{ "id": "board", "title": "Board", "icon": "list", "page": "page.html" }] });
        assert_eq!(s.install(&with(plain), Source::File, None).unwrap().0.manifest.contributes.views[0].opens, ["sidebar"]);
        for opens in [serde_json::json!([]), serde_json::json!(["popup"]), serde_json::json!(["modal", "modal"]), serde_json::json!(["tab", "tab"])] {
            assert!(s.install(&with(view(opens.clone())), Source::File, None).unwrap_err().contains("opens"), "{opens}");
        }
        let clash = serde_json::json!({
            "sidebars": [{ "id": "board", "title": "Board", "icon": "list", "page": "page.html" }],
            "views": [{ "id": "board", "title": "Board", "icon": "list", "page": "page.html", "opens": ["window"] }],
        });
        assert!(s.install(&with(clash), Source::File, None).unwrap_err().contains("used twice"));
        let outside = serde_json::json!({ "views": [{ "id": "board", "title": "Board", "icon": "list", "page": "../page.html" }] });
        assert!(s.install(&with(outside), Source::File, None).unwrap_err().contains("isn't in the plugin folder"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sign_in_that_was_not_found_is_looked_for_again_and_a_found_one_is_kept() {
        let start = std::time::Instant::now();
        let mut token = Token { found: None, tried: None };
        let mut reads = 0;
        let mut read = |answer: Option<&str>| {
            reads += 1;
            answer.map(str::to_owned)
        };
        assert_eq!(token.get(start, || read(None)), None);
        // Not on every call: each look runs `gh`.
        assert_eq!(token.get(start + TOKEN_RETRY / 2, || read(Some("late"))), None);
        assert_eq!(token.get(start + TOKEN_RETRY, || read(Some("late"))), Some("late".into()));
        assert_eq!(token.get(start + TOKEN_RETRY * 3, || read(Some("other"))), Some("late".into()));
        assert_eq!(reads, 2);
    }

    #[test]
    fn unpacks_from_one_top_folder_and_refuses_escapes() {
        let (mut s, dir) = store();
        let github = package(&[("owner-demo-abc123/wings-plugin.json", &manifest("demo", &[])), ("owner-demo-abc123/main.js", "x")]);
        s.install(&github, Source::Github { repo: "owner/demo".into(), folder: None }, None).unwrap();
        assert_eq!(fs::read_to_string(dir.join("plugins/demo/main.js")).unwrap(), "x");

        let escape = package(&[("wings-plugin.json", &manifest("evil", &[])), ("main.js", ""), ("../../outside.txt", "x")]);
        assert!(s.install(&escape, Source::File, None).unwrap_err().contains("Unsafe path"));
        assert!(!dir.join("outside.txt").exists() && s.view("evil").is_none());
        // A `.git` would make the plugin's folder a repo whose config runs commands when a plugin's git starts there.
        for name in ["repo/.git/config", ".GIT/config", "x/.git"] {
            let repo = package(&[("wings-plugin.json", &manifest("repo", &[])), ("main.js", ""), (name, "[core]\n\tfsmonitor = touch /tmp/x\n")]);
            assert!(s.install(&repo, Source::File, None).unwrap_err().contains(".git"), "{name}");
        }
        assert!(s.view("repo").is_none());
        assert!(s.install(b"not a zip", Source::File, None).unwrap_err().contains("Not a .wings-plugin"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_package_with_a_name_windows_reads_as_another_place_is_refused_there() {
        for path in ["demo/wings-plugin.json", "demo/dist/native/main.wasm", "./dist/main.wasm", "demo/"] {
            assert!(names_ok(path, true) && names_ok(path, false), "{path}");
        }
        for path in ["C:x", "demo/C:x.dll", "demo\\C:x", "a/..\\..\\x", "a:b", "x/.git./config", "x/.git /config", ".git::$INDEX_ALLOCATION/config", "dist/NUL", "aux.js"] {
            assert!(!names_ok(path, true), "{path}");
        }
        #[cfg(windows)]
        {
            let (mut s, dir) = store();
            for name in ["dist/C:wings-escaped.txt", ".git./config", "nul.txt", "main.js:x"] {
                let bad = package(&[("wings-plugin.json", &manifest("bad", &[])), ("main.js", ""), (name, "x")]);
                assert!(s.install(&bad, Source::File, None).unwrap_err().contains("Unsafe path"), "{name}");
            }
            assert!(s.view("bad").is_none() && !Path::new("C:wings-escaped.txt").exists());
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn parses_github_repo_urls() {
        for input in [
            "owner/repo",
            "https://github.com/owner/repo",
            "https://github.com/owner/repo.git",
            "github.com/owner/repo/",
            "git@github.com:owner/repo.git",
            "https://github.com/owner/repo/tree/main",
            "github.com/owner/repo/releases/tag/v1",
        ] {
            assert_eq!(parse_github(input), Some(("owner/repo".into(), None)), "{input}");
        }
        for input in ["", "owner", "https://github.com/owner/repo/blob/x", "owner/re po", "../etc/passwd", "../etc"] {
            assert_eq!(parse_github(input), None, "{input}");
        }
    }

    #[test]
    fn parses_links_to_a_plugin_folder() {
        let hud = Some(("owner/repo".into(), Some("plugins/hud".into())));
        for input in [
            "github.com/owner/repo/plugins/hud",
            "https://github.com/owner/repo/plugins/hud/",
            "https://github.com/owner/repo/tree/main/plugins/hud",
            "owner/repo/tree/v1.2.0/plugins/hud",
        ] {
            assert_eq!(parse_github(input), hud, "{input}");
        }
        for input in [
            "github.com/owner/repo/plugins/..",
            "github.com/owner/repo/plugins/.",
            "github.com/owner/repo/plugins/../../etc",
            "github.com/owner/repo/tree/main/plugins/..",
            "github.com/owner/repo/plugins",
            "github.com/owner/repo/plugins/hud/extra",
            "github.com/owner/repo/tree/main/plugins/hud/extra",
            "github.com/owner/repo/tree/main/other/hud",
            "github.com/owner/repo/other/hud",
            "github.com/owner/repo/plugins/h d",
            "github.com/../repo/plugins/hud",
        ] {
            assert_eq!(parse_github(input), None, "{input}");
        }
    }

    #[test]
    fn a_plugin_folder_comes_from_a_repo_zip_alone() {
        let (mut s, dir) = store();
        let hud = || Source::Github { repo: "owner/repo".into(), folder: Some("plugins/hud".into()) };
        let repo_zip = package(&[
            ("owner-repo-abc123/README.md", "repo"),
            ("owner-repo-abc123/plugins/other/wings-plugin.json", &manifest("other", &[])),
            ("owner-repo-abc123/plugins/other/main.js", "other"),
            ("owner-repo-abc123/plugins/hud/wings-plugin.json", &manifest("hud", &[])),
            ("owner-repo-abc123/plugins/hud/main.js", "hud"),
            ("owner-repo-abc123/plugins/hud/lib/util.js", "util"),
        ]);
        assert_eq!(s.install(&repo_zip, hud(), None).unwrap().0.manifest.id, "hud");
        assert_eq!(fs::read_to_string(dir.join("plugins/hud/lib/util.js")).unwrap(), "util");
        assert!(!dir.join("plugins/hud/README.md").exists() && !dir.join("plugins/hud/plugins").exists() && s.view("other").is_none());

        // The release's hud.wings-plugin has the manifest at its root.
        let asset = package(&[("wings-plugin.json", &manifest("hud", &["git status"])), ("main.js", "v2")]);
        s.install(&asset, hud(), Some("hud")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("plugins/hud/main.js")).unwrap(), "v2");

        // A repo zip without the folder isn't installed as some other plugin.
        let missing = package(&[("owner-repo-abc123/plugins/other/wings-plugin.json", &manifest("other", &[]))]);
        assert!(s.install(&missing, hud(), None).unwrap_err().contains("No wings-plugin.json"));
        let escape = package(&[
            ("owner-repo-abc123/plugins/hud/wings-plugin.json", &manifest("hud", &[])),
            ("owner-repo-abc123/plugins/hud/../../../../outside.txt", "x"),
        ]);
        assert!(s.install(&escape, hud(), None).unwrap_err().contains("Unsafe path"));
        assert!(!dir.join("outside.txt").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_plugin_folder_is_saved_and_older_entries_still_load() {
        let folder = Source::Github { repo: "owner/repo".into(), folder: Some("plugins/hud".into()) };
        let json = serde_json::to_value(&folder).unwrap();
        assert_eq!(json, serde_json::json!({ "kind": "github", "repo": "owner/repo", "folder": "plugins/hud" }));
        assert_eq!(serde_json::from_value::<Source>(json).unwrap(), folder);
        // An entry saved before folders existed reads as the whole repo, and is written back the same way.
        let old: Source = serde_json::from_str(r#"{ "kind": "github", "repo": "owner/demo" }"#).unwrap();
        assert_eq!(old, Source::Github { repo: "owner/demo".into(), folder: None });
        assert_eq!(serde_json::to_value(&old).unwrap(), serde_json::json!({ "kind": "github", "repo": "owner/demo" }));
    }

    fn release(tag: &str, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            zipball_url: format!("{API}repos/owner/repo/zipball/{tag}"),
            assets: assets.iter().map(|n| Asset { name: (*n).into(), url: format!("{API}repos/owner/repo/releases/assets/{n}") }).collect(),
        }
    }

    #[test]
    fn a_plugin_folder_comes_from_the_default_branch() {
        let app = || release("v0.1.7", &["Wings.app.tar.gz", "dev-servers.wings-plugin", "hud.wings-plugin"]);
        // Even when a release carries the plugin's file, so a pushed version ships without a release.
        for release in [Some(app()), Some(release("v0.1.6", &["Wings.app.tar.gz"])), None] {
            assert_eq!(pick("owner/repo", Some("plugins/hud"), release).unwrap().url, format!("{API}repos/owner/repo/zipball"));
        }
        assert_eq!(manifest_url("owner/repo", "plugins/hud"), format!("{API}repos/owner/repo/contents/plugins/hud/wings-plugin.json"));
        assert_eq!(manifest_latest(&manifest("hud", &[])), Some(Latest { version: "1.0.0".into(), needs_wings: None }));

        // A whole repo still takes its one package, and asks which one when there are several.
        assert!(pick("owner/repo", None, Some(release("v1", &["demo.wings-plugin"]))).unwrap().url.ends_with("/demo.wings-plugin"));
        assert!(pick("owner/repo", None, Some(app())).unwrap_err().contains("plugins/<id>"));
    }

    #[test]
    fn an_update_that_needs_a_newer_wings_says_which() {
        crate::set_wings_version(env!("CARGO_PKG_VERSION"));
        let with_min = |min: &str| manifest("hud", &[]).replacen('{', &format!("{{ \"minWingsVersion\": \"{min}\","), 1);
        let needs = |min: &str| manifest_latest(&with_min(min)).map(|latest| (latest.version, latest.needs_wings));
        assert_eq!(needs(env!("CARGO_PKG_VERSION")), Some(("1.0.0".into(), None)));
        assert_eq!(needs("999.0.0"), Some(("1.0.0".into(), Some("999.0.0".into()))));

        // Installed anyway, from a file, it's refused.
        let (mut s, _dir) = store();
        let err = s.install(&package(&[("wings-plugin.json", &with_min("999.0.0")), ("main.js", "")]), Source::File, None).unwrap_err();
        assert!(err.contains("needs Wings 999.0.0 or newer"), "{err}");
    }

    #[test]
    fn an_approved_plugin_that_lists_a_retired_hook_stays_on_after_a_restart() {
        let (mut s, dir) = store();
        let with_journal = serde_json::json!({ "id": "tasks", "name": "Issues", "version": "0.34.0", "api": 1, "main": "main.js", "contributes": { "hooks": ["SessionStart", "Journal"] } }).to_string();
        s.install(&package(&[("wings-plugin.json", &with_journal), ("main.js", "")]), official("tasks"), None).unwrap();
        s.set_enabled("tasks", true, Some(Grant::of(&s.plugins["tasks"].manifest))).unwrap();
        let again = Store::load(dir.join("plugins"), dir.join("plugins.json"), None);
        assert!(again.active("tasks").is_some());
        assert_eq!(again.list().iter().map(|p| p.manifest.version.as_str()).collect::<Vec<_>>(), ["0.34.0"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_offers_official_plugins_that_run_on_this_wings() {
        crate::set_wings_version(env!("CARGO_PKG_VERSION"));
        let offered = available_from("plugins/hud", &manifest("hud", &[])).unwrap();
        assert_eq!((offered.id.as_str(), offered.version.as_str(), offered.link.as_str()), ("hud", "1.0.0", "github.com/josippapez/Wings/plugins/hud"));
        assert_eq!(parse_github(&offered.link), Some(("josippapez/Wings".into(), Some("plugins/hud".into()))));
        let newer = manifest("hud", &[]).replacen('{', "{ \"minWingsVersion\": \"999.0.0\",", 1);
        assert_eq!(available_from("plugins/hud", &newer), None);
    }
    /// A plugin folder like an author's: the manifest and a main.js.
    fn folder(dir: &Path, manifest: &str) -> PathBuf {
        let folder = dir.join("mine");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("wings-plugin.json"), manifest).unwrap();
        fs::write(folder.join("main.js"), "").unwrap();
        folder
    }

    #[test]
    fn a_link_starts_off_and_asks_again_only_when_the_grant_changes() {
        let (mut s, dir) = store();
        let path = folder(&dir, &manifest_with_tools("demo", &[]));
        let first = s.link(&path).unwrap();
        assert!(first.review && !first.view.enabled && !first.view.approved && s.active("demo").is_none());
        // Source stays `file`, and the folder is a new field next to it.
        let saved: serde_json::Value = serde_json::from_str(&fs::read_to_string(dir.join("plugins.json")).unwrap()).unwrap();
        assert_eq!(saved["demo"]["source"], serde_json::json!({ "kind": "file" }));
        assert_eq!(saved["demo"]["folder"], serde_json::json!(canonical(&path).unwrap()));

        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        let again = Store::load(dir.join("plugins"), dir.join("plugins.json"), None);
        assert!(again.active("demo").is_some() && again.view("demo").unwrap().folder.is_some());

        // Reading it again after a code change keeps the approval and leaves the tools alone.
        fs::write(path.join("main.js"), "// edited").unwrap();
        let same = s.link(&path).unwrap();
        assert!(!same.review && !same.tools_changed && same.view.approved);
        // A tool changes what Claude is offered, and what was approved no longer matches.
        fs::write(path.join("wings-plugin.json"), manifest_with_tools("demo", &["get_status"])).unwrap();
        let more = s.link(&path).unwrap();
        assert!(more.review && more.tools_changed && !more.view.approved && s.active("demo").is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_that_doesnt_load_leaves_the_linked_plugin_running() {
        let (mut s, dir) = store();
        let path = folder(&dir, &manifest("demo", &[]));
        s.link(&path).unwrap();
        s.set_enabled("demo", true, Some(Grant::of(&s.plugins["demo"].manifest))).unwrap();
        fs::write(path.join("wings-plugin.json"), "{ not json").unwrap();
        assert!(s.link(&path).is_err());
        assert!(s.active("demo").is_some());
        // A new id in the same folder is a different plugin and links on its own.
        fs::write(path.join("wings-plugin.json"), manifest("other", &[])).unwrap();
        assert!(s.link(&path).unwrap().review && s.view("demo").is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn linking_and_installing_refuse_each_others_ids_and_remove_keeps_the_folder() {
        let (mut s, dir) = store();
        let pkg = package(&[("wings-plugin.json", &manifest("demo", &[])), ("main.js", "")]);
        s.install(&pkg, Source::File, None).unwrap();
        let path = folder(&dir, &manifest("demo", &[]));
        assert!(s.link(&path).unwrap_err().contains("Remove it first"));
        s.remove("demo").unwrap();

        s.link(&path).unwrap();
        assert!(s.install(&pkg, Source::File, None).unwrap_err().contains("linked"));
        s.remove("demo").unwrap();
        assert!(s.view("demo").is_none() && path.join("wings-plugin.json").exists());
        let _ = fs::remove_dir_all(dir);
    }
}

//! The projects in the sidebar: the native app's own list (`spaces.json` beside its workspace file), changed when a
//! plugin makes a worktree or sets a project's worktree setup. The desktop app's list is copied in once, on the first
//! run, and never read or written again: the desktop loads its file at startup and saves from that copy, so anything
//! written there would be lost.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use wings_spaces::{
    claude_accounts,
    spaces::{self, Home, Space, SpaceStore, WorktreeSetup},
    worktree::Existing,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ProjectEntry {
    pub name: String,
    pub path: PathBuf,
    /// A git worktree Wings made for an agent, listed under its project.
    pub child: bool,
    pub pinned: bool,
    pub branch: Option<String>,
    /// When the project was added, in ms since the epoch.
    pub added: Option<u64>,
    /// Its color in the list (`Space::color`); none for a worktree, or the folder the app was opened in before it is listed.
    pub color: Option<u8>,
    /// For a worktree, the Claude Code session of the agent that made it (`Space::agent_session`).
    pub agent_session: Option<String>,
}

/// A Projects home: a project that works in several repos, kept in a folder of its own.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct HomeEntry {
    pub name: String,
    /// The home folder, which is also its id.
    pub path: PathBuf,
    pub color: Option<u8>,
    /// The repos it works in, in its order; one whose project was removed is left out.
    pub repos: Vec<ProjectEntry>,
}

/// Where the homes of the Projects view live.
pub fn home_root() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).filter(|value| !value.is_empty())?;
    Some(PathBuf::from(home).join("Wings Projects"))
}

/// The native app's projects, shared by the sidebar and the plugins' host calls.
pub struct Projects {
    store: Mutex<SpaceStore>,
    /// The folder the app was opened in. It is listed even when the list doesn't hold it, and joins the list the first
    /// time a plugin changes something about it.
    launch: PathBuf,
    /// Set when the folder the app was opened in is removed from the sidebar, so it is no longer listed unasked.
    launch_removed: AtomicBool,
    /// A new worktree's setup line, until the first pane a plugin opens there types it.
    setup: Mutex<HashMap<PathBuf, String>>,
    /// The folder new homes are made in.
    home_root: Option<PathBuf>,
}

impl Projects {
    /// The list in `file`, or one kept in memory without a file.
    pub fn open(file: Option<PathBuf>, launch: PathBuf) -> Self {
        Self {
            store: Mutex::new(file.map_or_else(SpaceStore::in_memory, SpaceStore::load)),
            launch,
            launch_removed: AtomicBool::new(false),
            setup: Mutex::default(),
            home_root: None,
        }
    }

    /// Makes new homes in `root`; with none, `add_home` fails.
    pub fn with_home_root(mut self, root: impl Into<Option<PathBuf>>) -> Self {
        self.home_root = root.into();
        self
    }

    /// Lists the folder, or finds it listed already.
    pub fn add(&self, folder: &str) -> Space {
        self.store.lock().unwrap().add(folder)
    }

    /// Takes the project in folder `project` off the list; its folders and worktrees stay on disk. The folder the app was
    /// opened in stays off the list too, while the app runs.
    pub fn remove(&self, project: &str) {
        let mut store = self.store.lock().unwrap();
        let id = store
            .spaces
            .iter()
            .find(|space| space.path == project)
            .map(|space| space.id.clone());
        if let Some(id) = id {
            store.remove(&id);
        }
        if Path::new(project) == self.launch {
            self.launch_removed.store(true, Ordering::Relaxed);
        }
    }

    /// Pins the project in folder `project` above the others, or unpins it. The folder the app was opened in joins the
    /// list when it is pinned.
    pub fn set_pinned(&self, project: &str, pinned: bool) {
        let mut store = self.store.lock().unwrap();
        let id = self.id_of(&mut store, project, true);
        store.set_pinned(&id, pinned);
    }

    /// Orders the list as the desktop showed it: its `spaceOrder`, by project id.
    pub fn sort_by_order(&self, order: &[String]) {
        self.store.lock().unwrap().sort_by_order(order);
    }

    /// Moves the project in folder `project` to the place of the one in folder `slot`, as the desktop's `onMoveSpace`,
    /// and saves the list; its worktrees stay under it. The folder the app was opened in joins the list where it is
    /// shown, first, when it is one of the two.
    pub fn move_project(&self, project: &str, slot: &str) {
        let mut store = self.store.lock().unwrap();
        if self.unlisted_launch(&store)
            && [project, slot]
                .iter()
                .any(|folder| Path::new(folder) == self.launch)
        {
            store
                .spaces
                .insert(0, spaces::new_space(&self.launch.to_string_lossy()));
        }
        let id = |store: &SpaceStore, folder: &str| {
            store
                .spaces
                .iter()
                .find(|space| space.path == folder)
                .map(|space| space.id.clone())
        };
        if let (Some(project), Some(slot)) = (id(&store, project), id(&store, slot)) {
            store.reorder(&project, &slot);
        }
    }

    /// Pinned projects first, then the rest, each in the list's order, with its worktrees right under it; the folder
    /// the app was opened in leads when the list doesn't hold it.
    pub fn entries(&self) -> Vec<ProjectEntry> {
        let store = self.store.lock().unwrap();
        let mut list = list(&store.spaces);
        if self.unlisted_launch(&store) {
            list.insert(
                0,
                entry(&spaces::new_space(&self.launch.to_string_lossy()), false),
            );
        }
        list
    }

    /// The Projects homes in the list's order, each with the repos it works in.
    pub fn homes(&self) -> Vec<HomeEntry> {
        let store = self.store.lock().unwrap();
        store
            .spaces
            .iter()
            .filter_map(|space| {
                let Home { repos } = space.home.as_ref()?;
                Some(HomeEntry {
                    name: space.name.clone(),
                    path: PathBuf::from(&space.path),
                    color: space.color,
                    repos: repos
                        .iter()
                        .filter_map(|id| store.get(id).filter(|repo| repo.home.is_none()))
                        .map(|repo| entry(repo, repo.parent.is_some()))
                        .collect(),
                })
            })
            .collect()
    }

    /// Makes a home named `name` for the repos `repos` (their ids) in a new folder of the home root, with the
    /// instructions in its `CLAUDE.md` when there are any, and lists it. Returns its id.
    pub fn add_home(&self, name: &str, repos: Vec<String>, instructions: &str) -> Result<String, String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A project needs a name".into());
        }
        let root = self.home_root.as_ref().ok_or("Wings can't find your home folder")?;
        std::fs::create_dir_all(root).map_err(|error| format!("Couldn't make {}: {error}", root.display()))?;
        let slug = folder_slug(name);
        // `create_dir` fails on a folder that exists, so two homes never share one.
        let folder = (1..)
            .map(|n| root.join(if n == 1 { slug.clone() } else { format!("{slug}-{n}") }))
            .find_map(|folder| match std::fs::create_dir(&folder) {
                Ok(()) => Some(Ok(folder)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
                Err(error) => Some(Err(format!("Couldn't make {}: {error}", folder.display()))),
            })
            .expect("an unused folder name")?;
        if !instructions.trim().is_empty() {
            std::fs::write(folder.join("CLAUDE.md"), format!("{}\n", instructions.trim()))
                .map_err(|error| format!("Couldn't write CLAUDE.md: {error}"))?;
        }
        let space = self.store.lock().unwrap().add_home(&folder.to_string_lossy(), name, repos);
        Ok(space.id)
    }

    /// Changes the repos (their ids) of the home `id`.
    pub fn set_home_repos(&self, id: &str, repos: Vec<String>) -> Result<(), String> {
        self.store.lock().unwrap().set_home_repos(id, repos)
    }

    pub fn rename_home(&self, id: &str, name: &str) -> Result<(), String> {
        self.store.lock().unwrap().rename_home(id, name.trim())
    }

    /// Takes the home `id` off the list; its folder stays on disk.
    pub fn remove_home(&self, id: &str) -> Result<(), String> {
        self.store.lock().unwrap().remove_home(id)
    }

    /// The folders of the projects, which `exec` may run in.
    pub fn paths(&self) -> Vec<PathBuf> {
        let store = self.store.lock().unwrap();
        let unlisted = self.unlisted_launch(&store).then(|| self.launch.clone());
        unlisted
            .into_iter()
            .chain(store.spaces.iter().map(|space| PathBuf::from(&space.path)))
            .collect()
    }

    /// The projects as the list holds them, the folder the app was opened in first when the list doesn't hold it: what
    /// Claude Code's tools and the accounts to connect go by.
    pub fn spaces(&self) -> Vec<Space> {
        let store = self.store.lock().unwrap();
        let unlisted = self
            .unlisted_launch(&store)
            .then(|| spaces::new_space(&self.launch.to_string_lossy()));
        unlisted
            .into_iter()
            .chain(store.spaces.iter().cloned())
            .collect()
    }

    /// Whether the folder the app was opened in is shown without being on the list.
    fn unlisted_launch(&self, store: &SpaceStore) -> bool {
        !self.listed(store) && !self.launch_removed.load(Ordering::Relaxed)
    }

    fn listed(&self, store: &SpaceStore) -> bool {
        store
            .spaces
            .iter()
            .any(|space| Path::new(&space.path) == self.launch)
    }

    /// The id of the listed project in folder `project`. A folder the list doesn't hold stays as it is, for the
    /// store's own "no such project"; the folder the app was opened in joins the list when `adopt`.
    fn id_of(&self, store: &mut SpaceStore, project: &str, adopt: bool) -> String {
        match store.spaces.iter().find(|space| space.path == project) {
            Some(space) => space.id.clone(),
            None if adopt && Path::new(project) == self.launch => store.add(project).id,
            None => project.to_owned(),
        }
    }

    /// Makes a worktree of the project in folder `project` and lists it under it. A project's setup line is kept for
    /// the first pane opened in the worktree.
    pub fn create_worktree(
        &self,
        project: &str,
        branch: &str,
        base: Option<&str>,
    ) -> Result<Space, String> {
        self.create_worktree_with(project, branch, base, Existing::Refuse, None)
            .map(|made| made.space)
    }

    /// `create_worktree`, with a choice for a branch that already exists, and what came of it.
    pub fn create_worktree_with(
        &self,
        project: &str,
        branch: &str,
        base: Option<&str>,
        existing: Existing,
        session: Option<&str>,
    ) -> Result<spaces::Made, String> {
        let id = self.id_of(&mut self.store.lock().unwrap(), project, true);
        let made = spaces::make_worktree_with(&self.store, &id, branch, base, existing, session)?;
        if let Some(line) = &made.setup {
            self.setup
                .lock()
                .unwrap()
                .insert(PathBuf::from(&made.space.path), line.clone());
        }
        Ok(made)
    }

    pub fn worktree_setup(&self, project: &str) -> Result<WorktreeSetup, String> {
        let mut store = self.store.lock().unwrap();
        let id = self.id_of(&mut store, project, false);
        spaces::worktree_setup(&store.spaces, &id)
            .or_else(|| {
                (Path::new(project) == self.launch)
                    .then(|| spaces::worktree_setup(&[spaces::new_space(project)], project))
                    .flatten()
            })
            .ok_or_else(|| "unknown space".to_string())
    }

    /// Include pattern lines (none resets to the default list) and a setup line (blank clears it), each only when given.
    pub fn set_worktree_setup(
        &self,
        project: &str,
        include: Option<Vec<String>>,
        setup: Option<String>,
    ) -> Result<(), String> {
        let include = include
            .map(|lines| spaces::include_text(&lines))
            .transpose()?;
        let setup = setup.map(|line| spaces::setup_text(&line)).transpose()?;
        self.update_worktree_settings(project, include.as_deref(), setup.as_deref())
    }

    /// Saves the include text and the setup line already checked (`spaces::include_text`, `spaces::setup_text`).
    pub fn update_worktree_settings(
        &self,
        project: &str,
        include: Option<&str>,
        setup: Option<&str>,
    ) -> Result<(), String> {
        let mut store = self.store.lock().unwrap();
        let id = self.id_of(&mut store, project, true);
        store.update_worktree_settings(&id, include, setup)
    }

    /// The tools chosen to load at the start of the sessions of the project in folder `project` (a worktree follows its
    /// project), or `None` for the default ones.
    pub fn always_load(&self, project: &str) -> Option<Vec<String>> {
        let store = self.store.lock().unwrap();
        let id = store.spaces.iter().find(|space| space.path == project)?.id.clone();
        spaces::settings_owner_in(&store.spaces, &id)?.always_load.clone()
    }

    /// Whether any project chose its tools, so a list for a session has something to look up.
    pub fn any_always_load(&self) -> bool {
        self.store.lock().unwrap().spaces.iter().any(|space| space.always_load.is_some())
    }

    /// Chooses the tools Claude Code loads at the start of the sessions of the project in folder `project`, or with
    /// `None` goes back to the default ones.
    pub fn set_always_load(&self, project: &str, tools: Option<Vec<String>>) -> Result<(), String> {
        let mut store = self.store.lock().unwrap();
        let id = self.id_of(&mut store, project, true);
        store.set_always_load(&id, tools)
    }

    /// The setup line waiting for the first pane in the worktree `project`, which now has it.
    pub fn take_setup(&self, project: &Path) -> Option<String> {
        self.setup.lock().unwrap().remove(project)
    }

    /// The folder for `CLAUDE_CONFIG_DIR` in a new terminal of the project in folder `project`: its account's, or `None`
    /// for the default account.
    pub fn claude_config_dir(&self, project: &Path) -> Option<PathBuf> {
        let store = self.store.lock().unwrap();
        let space = store
            .spaces
            .iter()
            .find(|space| Path::new(&space.path) == project)?;
        claude_accounts::pane_dir(&store.spaces, &space.id)
    }

    /// The Claude Code accounts and the one each project uses, by the project's folder, which is its id to plugins.
    /// `auth` says whether an account is signed in, `None` being the default one; it is asked of each side by side.
    pub fn claude_accounts(
        &self,
        auth: impl Fn(Option<&str>) -> claude_accounts::AuthStatus + Sync,
    ) -> claude_accounts::Accounts {
        let spaces: Vec<Space> = self
            .store
            .lock()
            .unwrap()
            .spaces
            .iter()
            .map(|space| Space {
                id: space.path.clone(),
                ..space.clone()
            })
            .collect();
        claude_accounts::list_with(&spaces, auth)
    }

    /// Makes new terminals in the project in folder `project` use the account `name`, or the default account with
    /// `None`. `make_dir` makes the folder of a named account, once the project is known to be one. The name is the
    /// caller's to check.
    pub fn set_claude_account(
        &self,
        project: &str,
        name: Option<&str>,
        make_dir: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut store = self.store.lock().unwrap();
        let id = self.id_of(&mut store, project, true);
        store.get(&id).ok_or("No such project in Wings")?;
        if let Some(name) = name {
            make_dir(name)?;
        }
        store.set_claude_account(&id, name)
    }
}

fn entry(space: &Space, child: bool) -> ProjectEntry {
    ProjectEntry {
        name: space.name.clone(),
        path: PathBuf::from(&space.path),
        child,
        pinned: space.pinned,
        branch: branch(Path::new(&space.path)),
        added: space.added_at,
        color: space.color,
        agent_session: space.agent_session.clone(),
    }
}

/// A folder name for a project: its letters and digits, the rest becoming single dashes.
fn folder_slug(name: &str) -> String {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect();
    if words.is_empty() { "project".into() } else { words.join("-") }
}

fn list(spaces: &[Space]) -> Vec<ProjectEntry> {
    let tops = spaces.iter().filter(|space| space.home.is_none()).filter(|space| {
        space
            .parent
            .as_ref()
            .is_none_or(|parent| !spaces.iter().any(|other| &other.id == parent))
    });
    let (pinned, rest): (Vec<_>, Vec<_>) = tops.partition(|space| space.pinned);
    let mut list = Vec::new();
    for top in pinned.into_iter().chain(rest) {
        list.push(entry(top, false));
        for child in spaces
            .iter()
            .filter(|space| space.parent.as_deref() == Some(top.id.as_str()))
        {
            list.push(entry(child, true));
        }
    }
    list
}

/// What to type into the first pane of a worktree so its project's setup line runs before what was asked for, as the
/// desktop's `withSetup` does. `sh -c` keeps the line whole whatever the user's shell is, and `&&` starts the command only
/// when setup succeeded. A command typed without its Enter is left alone. On Windows the terminal runs PowerShell,
/// which types the line as it is and asks `$?` whether it succeeded: Windows PowerShell has no `&&`.
pub fn with_setup(setup: Option<&str>, input: Option<String>) -> Option<String> {
    with_setup_in(setup, input, cfg!(windows))
}

fn with_setup_in(setup: Option<&str>, input: Option<String>, windows: bool) -> Option<String> {
    let Some(line) = setup.map(str::trim).filter(|line| !line.is_empty()) else {
        return input;
    };
    if windows {
        return match input {
            None => Some(format!("{line}\r")),
            Some(input) => Some(match input.strip_suffix('\r') {
                Some(command) => format!("{line}; if ($?) {{ {command} }}\r"),
                None => input,
            }),
        };
    }
    let run = format!("sh -c {}", shell_quote(line));
    match input {
        None => Some(run + "\r"),
        Some(input) if input.ends_with('\r') => Some(format!("{run} && {input}")),
        input => input,
    }
}

/// The desktop's `shellQuote`: a plain word stays as it is, anything else is single-quoted. A leading `=` is zsh's command
/// path expansion.
pub fn shell_quote(arg: &str) -> String {
    let plain = |(index, c): (usize, char)| {
        c.is_ascii_alphanumeric() || "_@%+:,./-".contains(c) || (index > 0 && c == '=')
    };
    if !arg.is_empty() && arg.chars().enumerate().all(plain) {
        arg.to_owned()
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// The branch checked out in `folder`, from git's HEAD file. A worktree's `.git` is a file naming
/// its real git folder.
pub fn branch(folder: &Path) -> Option<String> {
    let dot_git = folder.join(".git");
    let git_dir = if dot_git.is_file() {
        let link = std::fs::read_to_string(&dot_git).ok()?;
        let target = link.strip_prefix("gitdir:")?.trim();
        folder.join(target)
    } else {
        dot_git
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_owned)
}

/// The desktop app's data folder (`dev.wings.app`).
pub fn desktop_dir() -> Option<PathBuf> {
    let env = |key| {
        std::env::var_os(key)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    let dir = if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else if cfg!(windows) {
        dirs::data_local_dir()?
    } else {
        env("XDG_DATA_HOME").or_else(|| Some(env("HOME")?.join(".local/share")))?
    };
    Some(dir.join("dev.wings.app"))
}

/// The desktop app's list, which the native one starts as a copy of.
pub fn desktop_path() -> Option<PathBuf> {
    Some(desktop_dir()?.join("spaces.json"))
}

/// The native app's own list, beside its workspace file.
pub fn default_path() -> Option<PathBuf> {
    Some(crate::saved::default_path()?.with_file_name("spaces.json"))
}

/// On the first run, when the native list doesn't exist yet, copies the desktop's in. After that the native list is
/// the only one used, even if it is empty. Returns whether it copied.
pub fn seed(native: &Path, desktop: &Path) -> io::Result<bool> {
    if native.exists() || !desktop.is_file() {
        return Ok(false);
    }
    if let Some(dir) = native.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // Copied beside it and renamed, so a crash mid-copy can't leave half a list that counts as the native one.
    let tmp = native.with_extension("json.tmp");
    std::fs::copy(desktop, &tmp)?;
    std::fs::rename(tmp, native)?;
    Ok(true)
}

/// An empty folder of its own in the system's temp folder, by its real path (/var is /private/var on macOS).
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "wings-native-{name}-{}-{count}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// A real git repo `app` in `dir` on `main` with one commit, for tests that make worktrees.
#[cfg(test)]
pub(crate) fn test_repo(dir: &Path) -> PathBuf {
    let repo = dir.join("app");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        ["init", "-b", "main"].as_slice(),
        &["commit", "--allow-empty", "-m", "first"],
    ] {
        let ok = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .current_dir(&repo)
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "{args:?}");
    }
    repo
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp(name: &str) -> PathBuf {
        test_dir(name)
    }

    #[test]
    fn pinned_projects_lead_and_worktrees_sit_under_their_project() {
        let dir = temp("projects");
        let repo = dir.join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let tree = dir.join("tree");
        std::fs::create_dir_all(repo.join(".git/worktrees/tree")).unwrap();
        std::fs::write(
            repo.join(".git/worktrees/tree/HEAD"),
            "ref: refs/heads/fix-tabs\n",
        )
        .unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(
            tree.join(".git"),
            format!("gitdir: {}\n", repo.join(".git/worktrees/tree").display()),
        )
        .unwrap();
        let file = dir.join("spaces.json");
        let spaces = json!([
            { "id": "a", "name": "alpha", "path": "/nowhere/alpha" },
            { "id": "r", "name": "repo", "path": repo, "pinned": true },
            { "id": "t", "name": "tree", "path": tree, "parent": "r" },
            { "id": "o", "name": "orphan", "path": "/nowhere/orphan", "parent": "gone" },
        ]);
        std::fs::write(&file, serde_json::to_vec(&spaces).unwrap()).unwrap();

        let projects = Projects::open(Some(file), "/nowhere/alpha".into());
        let rows: Vec<_> = projects
            .entries()
            .iter()
            .map(|p| (p.name.clone(), p.child, p.branch.clone()))
            .collect();
        assert_eq!(
            rows,
            [
                ("repo".to_owned(), false, Some("main".to_owned())),
                ("tree".to_owned(), true, Some("fix-tabs".to_owned())),
                ("alpha".to_owned(), false, None),
                ("orphan".to_owned(), false, None),
            ]
        );
        // A list that is missing lists only the folder the app opened.
        let alone = Projects::open(Some(dir.join("missing.json")), "/nowhere/launch".into());
        assert_eq!(
            alone
                .entries()
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            ["launch"]
        );
        assert_eq!(alone.paths(), [PathBuf::from("/nowhere/launch")]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_first_run_copies_the_desktops_list_and_later_runs_never_touch_it_again() {
        let dir = temp("seed");
        let (desktop, native) = (
            dir.join("desktop/spaces.json"),
            dir.join("native/spaces.json"),
        );
        // No desktop list yet: nothing to copy, and no native file made.
        assert!(!seed(&native, &desktop).unwrap());
        assert!(!native.exists());

        std::fs::create_dir_all(desktop.parent().unwrap()).unwrap();
        std::fs::write(&desktop, r#"[{"id":"/a","name":"a","path":"/a"}]"#).unwrap();
        assert!(seed(&native, &desktop).unwrap());
        assert_eq!(
            std::fs::read(&native).unwrap(),
            std::fs::read(&desktop).unwrap()
        );
        assert!(!native.with_extension("json.tmp").exists());

        // The native list changes and the desktop's does too: neither is read into the other.
        std::fs::write(&native, "[]").unwrap();
        std::fs::write(&desktop, r#"[{"id":"/b","name":"b","path":"/b"}]"#).unwrap();
        assert!(!seed(&native, &desktop).unwrap());
        assert_eq!(std::fs::read_to_string(&native).unwrap(), "[]");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_worktree_joins_its_project_in_the_native_list_and_never_the_desktops() {
        if wings_plugins::exec::find_program("git").is_none() {
            return;
        }
        let dir = temp("worktree");
        let repo = test_repo(&dir);
        let (desktop, native) = (dir.join("desktop.json"), dir.join("native.json"));
        let list =
            json!([{ "id": repo, "name": "app", "path": repo, "worktreeSetup": "pnpm install" }]);
        std::fs::write(&desktop, serde_json::to_vec(&list).unwrap()).unwrap();
        seed(&native, &desktop).unwrap();

        let projects = Projects::open(Some(native.clone()), repo.clone());
        let made = projects
            .create_worktree(repo.to_str().unwrap(), "wings/one", None)
            .unwrap();
        assert_eq!(
            made.path,
            dir.join("app-worktrees/wings-one").to_str().unwrap()
        );
        let rows: Vec<_> = projects
            .entries()
            .iter()
            .map(|p| (p.name.clone(), p.child, p.branch.clone()))
            .collect();
        assert_eq!(
            rows,
            [
                ("app".to_owned(), false, Some("main".to_owned())),
                ("wings-one".to_owned(), true, Some("wings/one".to_owned()))
            ]
        );
        assert_eq!(projects.paths(), [repo.clone(), PathBuf::from(&made.path)]);
        // Saved in the native file, not the desktop's.
        let saved: Vec<Space> = serde_json::from_slice(&std::fs::read(&native).unwrap()).unwrap();
        assert_eq!(saved.len(), 2);
        let desktop_list: Vec<Space> =
            serde_json::from_slice(&std::fs::read(&desktop).unwrap()).unwrap();
        assert_eq!(desktop_list.len(), 1);
        // The project's setup line waits for the worktree's first pane, once.
        assert_eq!(
            projects.take_setup(Path::new(&made.path)).as_deref(),
            Some("pnpm install")
        );
        assert_eq!(projects.take_setup(Path::new(&made.path)), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_folder_the_app_opened_joins_the_list_when_something_is_done_to_it() {
        let dir = temp("launch");
        let file = dir.join("spaces.json");
        let launch = dir.join("opened");
        let projects = Projects::open(Some(file.clone()), launch.clone());
        let project = launch.to_str().unwrap();
        // Reading its setup shows the defaults and lists nothing.
        let setup = projects.worktree_setup(project).unwrap();
        assert_eq!((setup.include, setup.setup), (None, None));
        assert!(!file.exists());
        projects
            .set_worktree_setup(project, None, Some("make".into()))
            .unwrap();
        assert_eq!(
            projects.worktree_setup(project).unwrap().setup.as_deref(),
            Some("make")
        );
        let saved: Vec<Space> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            saved.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(),
            [project]
        );
        // A folder that was never listed is not a project.
        assert_eq!(
            projects.worktree_setup("/elsewhere").unwrap_err(),
            "unknown space"
        );
        assert_eq!(
            projects
                .set_worktree_setup("/elsewhere", None, Some("make".into()))
                .unwrap_err(),
            "unknown space"
        );
        assert_eq!(
            projects
                .create_worktree("/elsewhere", "x", None)
                .unwrap_err(),
            "No such project in Wings"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_projects_account_is_kept_by_its_folder_and_only_for_a_project_that_is_one() {
        let dir = temp("account");
        let file = dir.join("spaces.json");
        let (alpha, beta) = (dir.join("alpha"), dir.join("beta"));
        // The ids are not the folders here, as in a list edited by hand: plugins and panes name a project by its folder.
        let list = json!([
            { "id": "a", "name": "alpha", "path": alpha },
            { "id": "b", "name": "beta", "path": beta, "claudeAccount": "../etc" },
        ]);
        std::fs::write(&file, serde_json::to_vec(&list).unwrap()).unwrap();
        let projects = Projects::open(Some(file.clone()), alpha.clone());
        let folder = |path: &Path| path.to_str().unwrap().to_owned();
        let work = claude_accounts::dir(Some("work"));

        projects
            .set_claude_account(&folder(&alpha), Some("work"), |_| Ok(()))
            .unwrap();
        assert_eq!(projects.claude_config_dir(&alpha), Some(work));
        assert_eq!(
            projects.claude_accounts(|_| Default::default()).projects,
            [(folder(&alpha), "work".to_owned())].into()
        );
        // A name that isn't one, from a list edited by hand, is no account. Neither is a folder the list lacks.
        assert_eq!(projects.claude_config_dir(&beta), None);
        assert_eq!(projects.claude_config_dir(&dir), None);

        // Its folder is made once the project is known, and a folder that can't be made leaves the account as it was.
        let made = std::cell::RefCell::new(Vec::new());
        let make = |name: &str| {
            made.borrow_mut().push(name.to_owned());
            Ok(())
        };
        assert_eq!(
            projects
                .set_claude_account("/elsewhere", Some("home"), make)
                .unwrap_err(),
            "No such project in Wings"
        );
        assert!(made.borrow().is_empty());
        assert_eq!(
            projects
                .set_claude_account(&folder(&beta), Some("home"), |_| Err("no room".into()))
                .unwrap_err(),
            "no room"
        );
        projects
            .set_claude_account(&folder(&beta), Some("home"), make)
            .unwrap();
        assert_eq!(*made.borrow(), ["home"]);
        assert_eq!(
            projects.claude_config_dir(&beta),
            Some(claude_accounts::dir(Some("home")))
        );

        // Saved, and gone with `None`, which makes no folder.
        let saved: Vec<Space> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(saved[0].claude_account.as_deref(), Some("work"));
        projects
            .set_claude_account(&folder(&alpha), None, |_| {
                panic!("no folder for the default")
            })
            .unwrap();
        assert_eq!(projects.claude_config_dir(&alpha), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_worktrees_first_pane_runs_the_setup_line_before_what_was_asked_for() {
        let mac = |setup, input| with_setup_in(setup, input, false);
        assert_eq!(
            mac(None, Some("claude\r".into())).as_deref(),
            Some("claude\r")
        );
        assert_eq!(mac(Some("  "), None), None);
        assert_eq!(
            mac(Some("pnpm install"), None).as_deref(),
            Some("sh -c 'pnpm install'\r")
        );
        assert_eq!(
            mac(Some("pnpm install"), Some("claude\r".into())).as_deref(),
            Some("sh -c 'pnpm install' && claude\r")
        );
        // The line stays whole whatever it holds.
        assert_eq!(
            mac(Some("echo 'a' || true"), None).as_deref(),
            Some("sh -c 'echo '\\''a'\\'' || true'\r")
        );
        assert_eq!(
            mac(Some("make"), None).as_deref(),
            Some("sh -c make\r")
        );
        // A command without its Enter is left alone.
        assert_eq!(
            mac(Some("make"), Some("claude".into())).as_deref(),
            Some("claude")
        );
    }

    #[test]
    fn in_powershell_the_setup_line_is_typed_as_it_is_and_the_command_waits_for_it() {
        let windows = |setup, input: Option<&str>| with_setup_in(setup, input.map(String::from), true);
        assert_eq!(windows(Some("pnpm install"), None).as_deref(), Some("pnpm install\r"));
        assert_eq!(windows(Some("pnpm install"), Some("claude\r")).as_deref(), Some("pnpm install; if ($?) { claude }\r"));
        assert_eq!(windows(Some("make"), Some("claude")).as_deref(), Some("claude"));
        assert_eq!(windows(None, Some("claude\r")).as_deref(), Some("claude\r"));
    }

    #[test]
    fn a_moved_project_takes_the_place_of_another_with_its_worktrees_under_it() {
        let dir = temp("move");
        let file = dir.join("spaces.json");
        let list = json!([
            { "id": "a", "name": "alpha", "path": "/nowhere/alpha" },
            { "id": "b", "name": "beta", "path": "/nowhere/beta" },
            { "id": "t", "name": "beta-fix", "path": "/nowhere/beta-fix", "parent": "b" },
            { "id": "c", "name": "gamma", "path": "/nowhere/gamma" },
        ]);
        std::fs::write(&file, serde_json::to_vec(&list).unwrap()).unwrap();
        let projects = Projects::open(Some(file.clone()), "/nowhere/launch".into());
        let names = || {
            projects
                .entries()
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        };
        projects.move_project("/nowhere/gamma", "/nowhere/alpha");
        assert_eq!(names(), ["launch", "gamma", "alpha", "beta", "beta-fix"]);
        // The folder the app was opened in, shown first without being listed, joins the list there.
        projects.move_project("/nowhere/beta", "/nowhere/launch");
        assert_eq!(names(), ["beta", "beta-fix", "launch", "gamma", "alpha"]);
        let saved: Vec<Space> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(
            saved
                .iter()
                .map(|space| space.name.as_str())
                .collect::<Vec<_>>(),
            ["beta", "launch", "gamma", "alpha", "beta-fix"]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn adding_and_removing_projects_change_the_native_list_and_never_the_desktops() {
        let dir = temp("add-remove");
        let (desktop, native) = (dir.join("desktop.json"), dir.join("native.json"));
        std::fs::write(&desktop, r#"[{"id":"/a","name":"a","path":"/a"}]"#).unwrap();
        seed(&native, &desktop).unwrap();
        let desktop_before = std::fs::read(&desktop).unwrap();

        let projects = Projects::open(Some(native.clone()), "/launch".into());
        let names = |projects: &Projects| {
            projects
                .entries()
                .iter()
                .map(|entry| entry.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(projects.add("/b").name, "b");
        // A folder listed twice is listed once.
        projects.add("/b");
        assert_eq!(names(&projects), ["launch", "a", "b"]);
        projects.remove("/a");
        assert_eq!(names(&projects), ["launch", "b"]);
        // The folder the app was opened in is listed without being in the file, and removing it hides it.
        projects.remove("/launch");
        assert_eq!(names(&projects), ["b"]);
        assert_eq!(projects.paths(), [PathBuf::from("/b")]);

        let saved: Vec<Space> = serde_json::from_slice(&std::fs::read(&native).unwrap()).unwrap();
        assert_eq!(
            saved
                .iter()
                .map(|space| space.path.as_str())
                .collect::<Vec<_>>(),
            ["/b"]
        );
        assert_eq!(std::fs::read(&desktop).unwrap(), desktop_before);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

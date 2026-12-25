//! Updates on Windows. A release is the installer (`installer/wings.iss`), which the app downloads, checks and runs once
//! more over the copy it installed. The installer waits for the app to close (`RUNNING`), moves the old files aside, puts
//! the new ones in, or the old ones back when anything fails, and starts Wings again either way.
//!
//! They meet in the update's own folder: `plan.json` is there while the app wants the update, the installer makes
//! `waiting` once it runs, and writes to `reason` why it changed nothing.
use super::{Available, Prepared, Result, Transport, VERSION, err, fetch, verify_file};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
    time::{Duration, Instant},
};

/// Feeds name it so. There is only this one: Windows on Arm runs it too.
pub const PLATFORM: &str = "windows-x86_64";
/// The prerelease that holds the beta's feed, which no Mac looks at. Until the beta ends, a Windows app looks nowhere
/// else, whatever its "Updates" setting says.
pub const FEED_TAG: &str = "windows-beta";
/// What a release's own tag starts with.
pub const TAG: &str = "windows-v";

/// What a copy of Wings that wasn't installed says about updates.
pub const UNPACKED: &str = "This Wings runs from a folder it was unpacked in, so it can't update itself. Get the \
                            installer from the releases page: it keeps your projects, tabs and settings.";
const ANOTHER: &str = "Another Wings is open. Close it, then try again.";

const FOLDER_PREFIX: &str = ".wings-update-";
const SETUP: &str = "setup.exe";
const PLAN: &str = "plan.json";
const LOG: &str = "install.log";
/// How long the installer may take to start. Windows' virus scanner reads all of it first.
const START_LIMIT: Duration = Duration::from_secs(60);

/// What the app that asked for an update leaves for the one that opens after it.
#[derive(Serialize, Deserialize)]
struct Plan {
    version: String,
    args: Vec<OsString>,
    /// Where the app was started, for a project named relative to it.
    folder: PathBuf,
}

/// The folder Wings is installed in. A copy that was unpacked has no uninstaller beside it.
pub(super) fn destination() -> Result<PathBuf> {
    installed_at(&std::env::current_exe().map_err(err)?)
}

fn installed_at(exe: &Path) -> Result<PathBuf> {
    exe.parent()
        .filter(|folder| folder.join("unins000.exe").is_file())
        .map(Path::to_owned)
        .ok_or_else(|| UNPACKED.into())
}

/// Where updates are downloaded: in the app's data, as the folder it is installed in is replaced.
fn updates() -> Result<PathBuf> {
    let state = crate::data_dir::state_file().ok_or("Windows has no folder for app data")?;
    Ok(state.with_file_name("updates"))
}

pub(super) fn prepare(available: &Available, target: &Path, transport: &impl Transport, progress: impl FnMut(u64)) -> Result<Prepared> {
    if !running::alone() {
        return Err(ANOTHER.into());
    }
    prepare_in(&updates()?, available, target, transport, progress)
}

fn prepare_in(
    updates: &Path,
    available: &Available,
    target: &Path,
    transport: &impl Transport,
    mut progress: impl FnMut(u64),
) -> Result<Prepared> {
    // What an update that failed left, with its log.
    let _ = fs::remove_dir_all(updates);
    fs::create_dir_all(updates).map_err(err)?;
    let directory = tempfile::Builder::new().prefix(FOLDER_PREFIX).tempdir_in(updates).map_err(err)?;
    let path = directory.path().join(SETUP);
    fetch(available, &path, transport, &mut progress)?;
    // Checked while it's held, so what was checked is what runs.
    let mut setup = hold(&path)?;
    verify_file(&mut setup, &available.release)?;
    Ok(Prepared { setup: Some(setup), directory, target: target.to_owned(), version: available.release.version.clone() })
}

/// Opens a file so that nothing else can change, move or delete it until it's closed.
fn hold(path: &Path) -> Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ
        options.share_mode(1);
    }
    options.open(path).map_err(err)
}

/// What the installer runs with. Its window shows how far it is, as Wings is closed meanwhile.
fn setup_args(directory: &Path, target: &Path) -> Vec<OsString> {
    let with = |name: &str, path: &Path| {
        let mut arg = OsString::from(name);
        arg.push(path);
        arg
    };
    let mut args: Vec<OsString> = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/NOCANCEL"].map(Into::into).into();
    args.extend([with("/DIR=", target), with("/LOG=", &directory.join(LOG)), with("/UPDATE=", directory)]);
    args
}

/// Starts the installer and returns once it waits for this app to close.
pub(super) fn launch(prepared: Prepared) -> Result<()> {
    if prepared.target != destination()? {
        return Err("The running app moved. Check for updates again.".into());
    }
    if !running::alone() {
        return Err(ANOTHER.into());
    }
    let directory = prepared.directory.path();
    let plan = Plan {
        version: prepared.version.clone(),
        args: super::startup_args().0,
        folder: std::env::current_dir().map_err(err)?,
    };
    fs::write(directory.join(PLAN), serde_json::to_vec(&plan).map_err(err)?).map_err(err)?;
    let mut setup = Command::new(directory.join(SETUP));
    setup.args(setup_args(directory, &prepared.target)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Err(error) = start(&mut setup, directory, START_LIMIT) {
        // Without the plan, an installer that comes up later ends by itself.
        let _ = fs::remove_file(directory.join(PLAN));
        return Err(error);
    }
    // The app that opens next removes the folder. The installer stays held until this one closes.
    std::mem::forget(prepared.setup);
    let _ = prepared.directory.keep();
    Ok(())
}

fn start(setup: &mut Command, directory: &Path, limit: Duration) -> Result<()> {
    let mut child = setup.spawn().map_err(|error| format!("The installer couldn't start: {error}"))?;
    let deadline = Instant::now() + limit;
    while !directory.join("waiting").exists() {
        if let Some(status) = child.try_wait().map_err(err)? {
            return Err(format!("The installer couldn't start ({status}). Nothing was changed."));
        }
        if Instant::now() > deadline {
            return Err("The installer didn't start. Nothing was changed.".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// How this app was opened again after an update.
#[derive(Debug, PartialEq)]
struct Restart {
    args: Vec<OsString>,
    directory: PathBuf,
    folder: PathBuf,
    /// What to say when the update didn't happen: this app is still the old one.
    failed: Option<String>,
}

fn restart(directory: PathBuf, updates: &Path, running: &str) -> Option<Restart> {
    // Only a folder this app makes is read, and removed after.
    if directory.parent() != Some(updates) || !directory.file_name()?.to_str()?.starts_with(FOLDER_PREFIX) {
        return None;
    }
    let plan: Plan = serde_json::from_slice(&fs::read(directory.join(PLAN)).ok()?).ok()?;
    let failed = (plan.version != running).then(|| {
        let reason = fs::read_to_string(directory.join("reason")).unwrap_or_default();
        let reason = if reason.is_empty() { "The installer stopped, and Wings was put back as it was." } else { &reason };
        format!("You still have Wings {running}. {reason}\n\nThe installer's log: {}", directory.join(LOG).display())
    });
    Some(Restart { args: plan.args, directory, folder: plan.folder, failed })
}

static RESTART: OnceLock<Option<Restart>> = OnceLock::new();

/// The arguments the app before the update had, in place of the installer's own (`args`), and the folder it started in.
pub(super) fn startup_args(args: Vec<OsString>, directory: Option<PathBuf>) -> (Vec<OsString>, Option<PathBuf>) {
    let restart = RESTART.get_or_init(|| {
        let restart = restart(directory?, &updates().ok()?, VERSION)?;
        let _ = std::env::set_current_dir(&restart.folder);
        Some(restart)
    });
    match restart {
        Some(restart) => (restart.args.clone(), Some(restart.directory.clone())),
        None => (args, None),
    }
}

/// Why the update that closed the app didn't happen, when it didn't.
pub fn failed() -> Option<String> {
    RESTART.get()?.as_ref()?.failed.clone()
}

/// Removes what the update left. The installer that opened this app may still be closing, and holds its file and log
/// until then. After an update that failed, its log stays.
pub(super) fn clean_up(directory: &Path) {
    let directory = directory.to_owned();
    let failed = failed().is_some();
    std::thread::spawn(move || {
        for _ in 0..30 {
            let removed = if failed { fs::remove_file(directory.join(SETUP)) } else { fs::remove_dir_all(&directory) };
            if removed.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

pub use running::mark_running;

/// The mark each running Wings holds, by which the installer (`AppMutex` in `installer/wings.iss`) and an update know one
/// is open.
mod running {
    #[cfg(windows)]
    use std::{os::windows::io::{FromRawHandle, OwnedHandle, RawHandle}, sync::Mutex};

    #[cfg(windows)]
    static HELD: Mutex<Option<OwnedHandle>> = Mutex::new(None);

    pub fn mark_running() {
        alone();
    }

    /// Whether no other Wings holds the mark, taking it again for this one.
    #[cfg(windows)]
    pub fn alone() -> bool {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateMutexW(security: *const std::ffi::c_void, owned: i32, name: *const u16) -> RawHandle;
        }
        const ERROR_ALREADY_EXISTS: i32 = 183;
        let name: Vec<u16> = "dev.wings.app.running\0".encode_utf16().collect();
        let mut held = HELD.lock().unwrap();
        // This app's own mark would look like another's.
        *held = None;
        // SAFETY: the name ends with a zero and outlives the call, and no security attributes means the default ones.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let found = std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS);
        if handle.is_null() {
            return false;
        }
        // SAFETY: the call above made this handle, and nothing else has it.
        *held = Some(unsafe { OwnedHandle::from_raw_handle(handle) });
        !found
    }

    #[cfg(not(windows))]
    pub fn alone() -> bool {
        true
    }
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;

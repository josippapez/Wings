//! Finds the agent CLIs (Claude Code, opencode, Codex) running in terminal panes and what they are doing.

use std::{fmt::Arguments, sync::OnceLock};

pub mod agent_activity;
pub mod ai;
pub mod detect;
pub mod history;
pub mod opencode;
pub mod opencode_turns;
pub mod program_status;
pub mod semantic;

/// The `space_id` of a pane that belongs to no project (the quick terminal): it starts in the home folder, and no
/// agent is detected in it, since the Agents list is grouped by project.
pub const NO_PROJECT: &str = "";

/// Whether an agent's path is absolute, `/…`, `C:\…`, `C:/…` or `\\…`, whichever system reads it.
fn is_absolute(path: &str) -> bool {
    path.starts_with('/') || path.starts_with(r"\\") || matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// The program a name or an `argv[0]` names. On Windows without its folder, `.exe` and case.
fn program_name(path: &std::ffi::OsStr, windows: bool) -> std::ffi::OsString {
    if !windows {
        return std::path::Path::new(path).file_name().unwrap_or(path).to_owned();
    }
    let path = path.to_string_lossy().to_lowercase();
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
    name.strip_suffix(".exe").unwrap_or(name).into()
}

#[cfg(test)]
#[test]
fn reads_windows_paths_and_program_names() {
    for path in ["/a", r"C:\a", "c:/a", r"\\nas\a"] {
        assert!(is_absolute(path), "{path}");
    }
    assert!(!is_absolute("src/a") && !is_absolute(r"src\a") && !is_absolute("C:a"));
    let name = |path: &str, windows| program_name(std::ffi::OsStr::new(path), windows).into_string().unwrap();
    assert_eq!(name(r"C:\Users\me\.local\bin\Claude.EXE", true), "claude");
    assert_eq!(name("pwsh.exe", true), "pwsh");
    assert_eq!(name("/opt/bin/claude", false), "claude");
    assert_eq!(name("Claude.exe", false), "Claude.exe", "the Mac's names stay as they are");
}

static LOGGER: OnceLock<fn(Arguments)> = OnceLock::new();

/// Sends this crate's log lines to `logger`. Until it is set they go to stderr. Only the first call counts.
pub fn set_logger(logger: fn(Arguments)) {
    let _ = LOGGER.set(logger);
}

fn log(message: Arguments) {
    match LOGGER.get() {
        Some(logger) => logger(message),
        None => eprintln!("{message}"),
    }
}

macro_rules! log_line {
    ($($arg:tt)*) => { $crate::log(format_args!($($arg)*)) };
}
pub(crate) use log_line;

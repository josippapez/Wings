//! Paths by Windows' rules. One folder has many spellings there (git prints `C:/x/y`, the system `C:\x\y`,
//! `canonicalize` `\\?\C:\x\y`), a name can mean a device or a file's hidden stream, and asking the disk about a network
//! path sends the user's login to that server, so a path from a plugin, a page or an agent is judged as text first. The
//! rules take the platform, so they are tested everywhere.

use std::{
    io,
    path::{Path, PathBuf},
};

/// `path` in its one form: on Windows with `\`, an uppercase drive letter, no `\\?\` and no trailing `\`. Elsewhere it
/// is left as it is.
pub fn plain_in(path: &str, windows: bool) -> String {
    if !windows {
        return path.to_string();
    }
    let path = path.replace('/', r"\");
    let mut path = match (path.strip_prefix(r"\\?\UNC\"), path.strip_prefix(r"\\?\")) {
        (Some(share), _) => format!(r"\\{share}"),
        (None, Some(rest)) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => path,
    };
    if path.as_bytes().get(1) == Some(&b':') && path.as_bytes()[0].is_ascii_lowercase() {
        path[..1].make_ascii_uppercase();
    }
    while path.ends_with('\\') && !path.ends_with(r":\") && path.len() > 1 {
        path.pop();
    }
    path
}

/// `plain_in` for this system.
pub fn plain_str(path: &str) -> String {
    plain_in(path, cfg!(windows))
}

/// `plain_str` of a path; one that isn't text stays as it is.
pub fn plain(path: &Path) -> PathBuf {
    path.to_str().map_or_else(|| path.to_path_buf(), |text| PathBuf::from(plain_str(text)))
}

/// `Path::canonicalize` without `\\?\` where the plain form names the same file: git and most other programs can't use
/// the long one, and it equals no path that came from anywhere else.
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// Whether `path` starts on a drive, `C:\` or `C:/`.
pub fn on_a_drive(path: &str) -> bool {
    matches!(path.as_bytes(), [drive, b':', b'\\' | b'/', ..] if drive.is_ascii_alphabetic())
}

/// Whether the disk may be asked about a path that came from outside the app (a plugin's or an agent's call, git's
/// output). Windows sends the user's login to the server of a network path as soon as anything asks about it, so there
/// it is checked as text first: a path on a drive, or one inside a project the user already has open (`projects`). No
/// part of it may name a device (`COM1`), or a stream of a file (`x.exe::$DATA` is `x.exe` with another ending).
pub fn may_open_in<'a>(path: &str, projects: impl IntoIterator<Item = &'a str>, windows: bool) -> bool {
    if !windows {
        return true;
    }
    let path = plain_in(path, true);
    let rest = if on_a_drive(&path) {
        path[3..].to_owned()
    } else {
        let path = path.to_lowercase();
        let inside = projects.into_iter().find_map(|project| {
            let project = plain_in(project, true).to_lowercase();
            path.strip_prefix(&project).filter(|rest| !project.is_empty() && (rest.is_empty() || rest.starts_with('\\'))).map(str::to_owned)
        });
        match inside {
            Some(rest) if !rest.split('\\').any(|part| part == "..") => rest,
            _ => return false,
        }
    };
    !rest.contains(':') && !rest.split('\\').any(names_a_device)
}

/// `may_open_in` for this system.
pub fn may_open<'a>(path: &str, projects: impl IntoIterator<Item = &'a str>) -> bool {
    may_open_in(path, projects, cfg!(windows))
}

/// Whether Windows opens a device for this file name, whatever its folder and ending are: `NUL`, `com1.txt`.
fn names_a_device(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_uppercase();
    let numbered = |rest: &str| matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "\u{b9}" | "\u{b2}" | "\u{b3}");
    matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL") || base.strip_prefix("COM").or_else(|| base.strip_prefix("LPT")).is_some_and(numbered)
}

/// Whether a file can be given this name and keep it. Windows gives a file `a:b` as a stream of `a`, drops a dot or a
/// space at the end (so `.git.` is `.git`), and opens a device for names like `NUL`. Elsewhere any name without `/` is.
pub fn file_name_ok(name: &str, windows: bool) -> bool {
    let forbidden = |c: char| c.is_ascii_control() || r#"<>:"/\|?*"#.contains(c);
    !name.is_empty() && if windows { !name.contains(forbidden) && !name.ends_with(['.', ' ']) && !names_a_device(name) } else { !name.contains('/') }
}

/// Where a command that names no folder runs: the top of the disk, which isn't inside any repo.
pub fn nowhere() -> PathBuf {
    if cfg!(windows) {
        let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        return PathBuf::from(drive + r"\");
    }
    PathBuf::from("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_spelling_of_a_windows_folder_is_one() {
        for spelled in [r"C:\work\app", "C:/work/app", "c:/work/app/", r"\\?\C:\work\app", r"\\?\c:\work\app\"] {
            assert_eq!(plain_in(spelled, true), r"C:\work\app", "{spelled}");
            assert_eq!(plain_in(spelled, false), spelled, "left alone elsewhere");
        }
        assert_eq!(plain_in("c:/", true), r"C:\");
        assert_eq!(plain_in(r"\\?\UNC\server\share\app", true), r"\\server\share\app");
    }

    #[test]
    fn a_network_path_from_outside_opens_only_inside_an_open_project() {
        let open = [r"C:\work\app", r"\\nas\code\app"];
        for path in [
            r"C:\other",
            "d:/x",
            r"\\?\C:\other",
            r"C:\work\..\other",
            r"\\nas\code\app",
            r"\\NAS\code\app\src",
            "//nas/code/app/src",
            r"\\?\UNC\nas\code\app",
            r"C:\console\com10\nullable.txt",
        ] {
            assert!(may_open_in(path, open, true), "{path}");
        }
        for path in [
            r"\\server\share",
            "//server/share",
            r"/\server\share",
            r"\\?\UNC\server\share",
            r"\??\UNC\server\share",
            r"\\nas\code\application",
            r"\\nas\code\app\..\x",
            r"\\.\pipe\x",
            r"\\.\C:\x",
            "work",
            "C:work",
            "/work",
            r"\work",
            "",
            // A stream or a device, not the file its name looks like.
            r"C:\x\run.exe::$DATA",
            r"C:\x\notes.txt:run.exe",
            r"C:\x\COM1",
            r"C:\x\nul.txt",
            r"C:\aux\x",
        ] {
            assert!(!may_open_in(path, open, true), "{path}");
            assert!(may_open_in(path, open, false), "{path}: only Windows reads it so");
        }
        assert!(!may_open_in(r"\\server\share", [""], true), "a project without a path opens nothing");
    }

    #[test]
    fn a_file_name_windows_reads_as_something_else_is_refused() {
        for name in ["main.wasm", ".git", "com10", "console.log", "a b", "nullable", "ünï"] {
            assert!(file_name_ok(name, true) && file_name_ok(name, false), "{name}");
        }
        for name in ["C:x", "a:b", ".git.", ".git ", ".git::$INDEX_ALLOCATION", "nul", "NUL.tar.gz", "Com1", "lpt9.txt", "COM\u{b9}", "aux .txt", "a?", "a\\b", "a\u{1}b"] {
            assert!(!file_name_ok(name, true), "{name}");
            assert!(file_name_ok(name, false), "{name}: a name like any other elsewhere");
        }
        assert!(!file_name_ok("", false) && !file_name_ok("a/b", false));
    }

    /// Windows itself opens a device for each name the rule refuses, and gives back a canonical path without `\\?\`.
    #[cfg(windows)]
    #[test]
    fn a_canonical_path_is_one_other_programs_take() {
        let dir = std::env::temp_dir().join(format!("wings-paths-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let found = canonical(&dir).unwrap();
        let text = found.to_str().unwrap();
        assert!(on_a_drive(text) && plain_str(text) == text, "{text}");
        assert!(may_open(dir.canonicalize().unwrap().to_str().unwrap(), []), "the long form is still a path on a drive");
        assert!(nowhere().is_dir());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

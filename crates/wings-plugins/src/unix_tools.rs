//! The small Unix programs plugins run, answered by Wings itself on Windows, which comes with none of them. Only the
//! forms the plugins use, with the exit codes and the words the real ones give. The `cat` or `ls` that Git brings along
//! never runs instead, so what a plugin gets doesn't depend on what else is installed.

use std::{
    fs::File,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
};

use crate::{
    exec::{ExecResult, OnLine, EXEC_OUTPUT_LIMIT, EXEC_OUTPUT_TOO_LARGE},
    paths::{may_open_in, plain_in},
};

const PROGRAMS: [&str; 4] = ["cat", "ls", "test", "trash"];

/// Whether Wings answers `program` itself on this system.
pub(crate) fn answers(program: &str) -> bool {
    cfg!(windows) && PROGRAMS.contains(&program)
}

/// Runs `program` with `args`, once the manifest allows both. Another form than these is refused.
pub(crate) fn run(program: &str, args: &[String], cwd: Option<&Path>, on_line: Option<OnLine>) -> Result<ExecResult, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let at = |path: &str| place(path, cwd, cfg!(windows)).ok_or_else(|| format!("{program} may not open {path}"));
    let operand = |path: &str| !path.is_empty() && !path.starts_with('-');
    let result = match (program, args.as_slice()) {
        ("test", ["-e", path]) => answer(if at(path)?.exists() { Ok(String::new()) } else { Err(None) }),
        ("test", ["-d", path]) => answer(if at(path)?.is_dir() { Ok(String::new()) } else { Err(None) }),
        ("cat", [path]) if operand(path) => said("cat", path, cat(&at(path)?)),
        ("ls", ["-1", "-p", path]) if operand(path) => said("ls", path, ls(&at(path)?, path)),
        ("trash", [path]) if operand(path) => said("trash", path, trash(&at(path)?).map(|()| String::new())),
        _ => return Err(format!("On Windows, Wings runs only cat <file>, ls -1 -p <folder>, test -d or -e <path> and trash <path>, not {program} {}", args.join(" "))),
    };
    if result.stdout.len() as u64 > EXEC_OUTPUT_LIMIT {
        return Err(EXEC_OUTPUT_TOO_LARGE.into());
    }
    if let Some(on_line) = on_line {
        result.stdout.lines().chain(result.stderr.lines()).for_each(|line| on_line(line.trim_end()));
    }
    Ok(result)
}

/// Where `path` is on the disk, if the disk may be asked about it. Nothing there is looked at yet.
fn place(path: &str, cwd: Option<&Path>, windows: bool) -> Option<PathBuf> {
    let cwd_text = cwd.and_then(Path::to_str);
    if !windows {
        return Some(cwd.map_or_else(|| PathBuf::from(path), |cwd| cwd.join(path)));
    }
    if may_open_in(path, cwd_text, true) {
        return Some(PathBuf::from(plain_in(path, true)));
    }
    // One relative to `cwd`: not `\x` or `C:x`, which start elsewhere.
    let cwd = cwd_text.filter(|_| !path.is_empty() && !path.starts_with(['/', '\\']))?;
    let joined = format!(r"{}\{path}", plain_in(cwd, true).trim_end_matches('\\'));
    may_open_in(&joined, [cwd], true).then(|| PathBuf::from(joined))
}

fn answer(done: Result<String, Option<String>>) -> ExecResult {
    match done {
        Ok(stdout) => ExecResult { code: Some(0), stdout, stderr: String::new() },
        Err(why) => ExecResult { code: Some(1), stdout: String::new(), stderr: why.unwrap_or_default() },
    }
}

/// What a program says of how it went: `cat: notes.md: No such file or directory`.
fn said(program: &str, path: &str, done: io::Result<String>) -> ExecResult {
    answer(done.map_err(|error| {
        let why = match error.kind() {
            // What chat reads to tell a file that isn't there from one it can't read.
            ErrorKind::NotFound | ErrorKind::NotADirectory => "No such file or directory".into(),
            ErrorKind::PermissionDenied => "Permission denied".into(),
            ErrorKind::IsADirectory => "Is a directory".into(),
            _ => error.to_string(),
        };
        Some(format!("{program}: {path}: {why}\n"))
    }))
}

fn cat(file: &Path) -> io::Result<String> {
    if file.is_dir() {
        return Err(ErrorKind::IsADirectory.into());
    }
    let mut bytes = Vec::new();
    // One byte past the limit is read to tell a file that is over it.
    File::open(file)?.take(EXEC_OUTPUT_LIMIT + 1).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// One name a line, sorted, without those that start with a dot; a folder's ends in `/`, a link's doesn't.
fn ls(dir: &Path, path: &str) -> io::Result<String> {
    if !std::fs::metadata(dir)?.is_dir() {
        return Ok(format!("{path}\n"));
    }
    let mut names = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with('.') {
            names.push(if entry.file_type()?.is_dir() { name + "/" } else { name });
        }
    }
    names.sort_by(|a, b| a.trim_end_matches('/').cmp(b.trim_end_matches('/')));
    Ok(names.iter().map(|name| format!("{name}\n")).collect())
}

/// Moves `path` to the Recycle Bin, or fails and leaves it where it is.
///
/// Not with `IFileOperation` or `SHFileOperationW`: both delete for good what they can't recycle, such as a folder
/// larger than the bin may hold, and no flag makes them fail instead. `RecycleItem` only recycles.
#[cfg(windows)]
fn trash(path: &Path) -> io::Result<()> {
    use windows::{
        core::HSTRING,
        Win32::{
            System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
            UI::Shell::{
                BHID_Transfer, FOLDERID_RecycleBinFolder, IShellItem, ITransferSource, SHCreateItemFromParsingName, SHGetKnownFolderItem, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
                COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, KF_FLAG_DEFAULT, TSF_NORMAL,
            },
        },
    };
    std::fs::symlink_metadata(path)?;
    // The shell takes only a full path with `\`.
    let path = HSTRING::from(std::path::absolute(path)?.as_os_str());
    let recycle = move || -> windows::core::Result<()> {
        // SAFETY: this thread is its own, COM is set up on it first and closed after everything made here is dropped.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let moved = (|| {
                let item: IShellItem = SHCreateItemFromParsingName(&path, None)?;
                let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
                let source: ITransferSource = item.GetParent()?.BindToHandler(None, &BHID_Transfer)?;
                source.RecycleItem(&item, &bin, TSF_NORMAL.0 as u32).map(drop)
            })();
            CoUninitialize();
            moved
        }
    };
    let moved = std::thread::spawn(recycle).join().map_err(|_| io::Error::other("the Recycle Bin couldn't be reached"))?;
    moved.map_err(|error| match error.code() {
        COPYENGINE_E_RECYCLE_SIZE_TOO_BIG => io::Error::other("it is too large for the Recycle Bin, so it was left where it is"),
        COPYENGINE_E_RECYCLE_BIN_NOT_FOUND | COPYENGINE_E_RECYCLE_FORCE_NUKE => io::Error::other("this drive has no Recycle Bin, so it was left where it is"),
        COPYENGINE_E_RECYCLE_PATH_TOO_LONG => io::Error::other("its path is too long for the Recycle Bin, so it was left where it is"),
        _ => io::Error::other(error.message()),
    })
}

/// The real `trash` runs everywhere else.
#[cfg(not(windows))]
fn trash(_: &Path) -> io::Result<()> {
    Err(ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, sync::Arc};

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("wings-unix-tools-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("notes/deep")).unwrap();
        for (name, text) in [("b.md", "one\r\ntwo\n"), ("a.md", "ünï"), (".hidden", "x"), ("notes.txt", "")] {
            fs::write(dir.join(name), text).unwrap();
        }
        dir
    }

    #[test]
    fn answers_as_the_real_programs_do() {
        let dir = folder("forms");
        let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
        let calls = [
            ("cat", args(&[&path("b.md")])),
            ("cat", args(&["a.md"])),
            ("cat", args(&[&path("missing.md")])),
            ("cat", args(&[&path("b.md/x")])),
            ("cat", args(&[&path("notes")])),
            ("ls", args(&["-1", "-p", dir.to_str().unwrap()])),
            ("ls", args(&["-1", "-p", &path("notes/deep")])),
            ("ls", args(&["-1", "-p", &path("missing")])),
            ("test", args(&["-e", &path("a.md")])),
            ("test", args(&["-e", &path("missing")])),
            ("test", args(&["-d", &path("notes")])),
            ("test", args(&["-d", &path("a.md")])),
        ];
        let mut answers = Vec::new();
        for (program, args) in &calls {
            let ours = run(program, args, Some(&dir), None).unwrap();
            #[cfg(unix)]
            {
                let real = std::process::Command::new(program).args(args).current_dir(&dir).env("LC_ALL", "C").output().unwrap();
                assert_eq!(ours.code.map(|code| code == 0), Some(real.status.success()), "{program} {args:?}");
                assert_eq!(ours.stdout, String::from_utf8_lossy(&real.stdout), "{program} {args:?}");
                // The last words are what a plugin reads: `x/y` with `x` a file is "Not a directory" there.
                let missing = |said: &str| said.contains("No such file or directory") || said.contains("Not a directory");
                assert_eq!(missing(&ours.stderr), missing(&String::from_utf8_lossy(&real.stderr)), "{program} {args:?}: {}", ours.stderr);
            }
            answers.push((ours.code.unwrap(), ours.stdout));
        }
        let expected = [
            (0, "one\r\ntwo\n"),
            (0, "ünï"),
            (1, ""),
            (1, ""),
            (1, ""),
            (0, "a.md\nb.md\nnotes/\nnotes.txt\n"),
            (0, ""),
            (1, ""),
            (0, ""),
            (1, ""),
            (0, ""),
            (1, ""),
        ];
        assert_eq!(answers, expected.map(|(code, out)| (code, out.to_owned())));
        assert!(run("cat", &args(&["missing.md"]), Some(&dir), None).unwrap().stderr.contains("No such file or directory"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn another_form_is_refused_and_a_long_file_too() {
        let dir = folder("limits");
        for (program, words) in [("cat", &["-n", "a.md"][..]), ("cat", &["-n"]), ("cat", &[]), ("cat", &["a.md", "b.md"]), ("ls", &["-l"]), ("ls", &["-R", "-p", "."]), ("test", &["-f", "a.md"]), ("test", &["a", "=", "a"]), ("trash", &["-v"]), ("trash", &["a.md", "b.md"])] {
            assert!(run(program, &args(words), Some(&dir), None).unwrap_err().starts_with("On Windows"), "{program} {words:?}");
        }
        fs::write(dir.join("long"), vec![b'x'; EXEC_OUTPUT_LIMIT as usize + 1]).unwrap();
        assert_eq!(run("cat", &args(&["long"]), Some(&dir), None).unwrap_err(), EXEC_OUTPUT_TOO_LARGE);
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = lines.clone();
        run("cat", &args(&["b.md"]), Some(&dir), Some(Arc::new(move |line| sink.lock().unwrap().push(line.to_owned())))).unwrap();
        assert_eq!(*lines.lock().unwrap(), ["one", "two"]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_is_judged_before_the_disk_is_asked() {
        let on = |path: &str, cwd: &str| place(path, Some(Path::new(cwd)), true).map(|path| path.to_str().unwrap().to_owned());
        assert_eq!(on(r"notes\a.md", r"C:\work").as_deref(), Some(r"C:\work\notes\a.md"));
        assert_eq!(on("notes/a.md", r"C:\").as_deref(), Some(r"C:\notes/a.md"));
        assert_eq!(on("src", r"\\nas\code\app").as_deref(), Some(r"\\nas\code\app\src"));
        for path in [r"\\server\share\x", "//server/share/x", r"\??\UNC\server\x", r"\x", "/x", "C:x", "a:b", "CON", r"notes\COM1", r"C:\work\a.md::$DATA", ""] {
            assert_eq!(on(path, r"C:\work"), None, "{path}");
        }
        assert_eq!(on(r"..\other", r"\\nas\code\app"), None, "out of the project on a share");
        assert_eq!(place("a.md", None, true), None);
    }

    #[cfg(windows)]
    #[test]
    fn trash_moves_a_folder_to_the_recycle_bin_and_leaves_what_the_bin_cannot_take() {
        let dir = folder("trash");
        let (done, ended) = std::sync::mpsc::channel();
        let root = dir.clone();
        std::thread::spawn(move || {
            // Forward slashes too, as a page that joins paths may write them.
            let gone = run("trash", &args(&[&root.join("notes").to_str().unwrap().replace('\\', "/")]), None, None).unwrap();
            // A sparse file of 1 TiB, larger than any bin: `IFileOperation` deletes it for good or asks in a dialog.
            let huge = root.join("huge.bin");
            let file = File::create(&huge).unwrap();
            let sparse = std::process::Command::new("fsutil").args(["sparse", "setflag"]).arg(&huge).output().unwrap();
            assert!(sparse.status.success(), "{sparse:?}");
            file.set_len(1 << 40).unwrap();
            drop(file);
            let kept = run("trash", &args(&["huge.bin"]), Some(&root), None).unwrap();
            let missing = run("trash", &args(&["missing"]), Some(&root), None).unwrap();
            let _ = done.send((gone, kept, missing));
        });
        let (gone, kept, missing) = ended.recv_timeout(std::time::Duration::from_secs(90)).expect("trash didn't return");
        assert_eq!((gone.code, gone.stderr.as_str()), (Some(0), ""));
        assert!(!dir.join("notes").exists());
        assert!(kept.code == Some(1) && kept.stderr.contains("left where it is") && dir.join("huge.bin").exists(), "{}", kept.stderr);
        assert!(missing.code == Some(1) && missing.stderr.contains("No such file or directory"), "{}", missing.stderr);
        fs::remove_dir_all(&dir).unwrap();
    }
}

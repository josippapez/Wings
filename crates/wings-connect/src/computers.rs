//! `wings computers`, `wings run` and `wings copy`: your other computers from a terminal, and from Claude's Bash. They read
//! the list Settings keeps and connect by themselves, so they work with Wings closed, and a long command isn't cut off by
//! anything between it and the terminal.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::Command,
};

use wings_computers::{
    ssh::{self, Keys},
    Computer, Family, Store,
};

use crate::cli::{fail, IDENTIFIER};

const RUN_USAGE: &str = "Usage: wings run <computer> [--in <folder>] '<command>'

Runs a command on one of your other computers, in PowerShell on Windows and your shell elsewhere, and exits as it does.
With `-` for the command, reads it from standard input, for a script of several lines.";
const COPY_USAGE: &str = "Usage: wings copy <from> <to>, with <computer>:<path> for one of them

  wings copy model.bin gaming-pc:Desktop      A file or a folder to it
  wings copy 'gaming-pc:C:\\logs\\a.txt' .      And from it";

/// Where Settings keeps your other computers.
pub fn folder() -> Option<PathBuf> {
    Some(Store::folder(&dirs::data_local_dir()?.join(IDENTIFIER)))
}

fn store() -> Result<Store, String> {
    Store::load(&folder().ok_or("Couldn't find the app data folder")?)
}

/// What Claude is told of them when a session starts, also with Wings closed.
pub(crate) fn told() -> Option<String> {
    store().ok()?.told()
}

fn unknown(store: &Store, name: &str) -> String {
    let names: Vec<String> = store.computers.iter().map(Computer::handle).collect();
    match names.is_empty() {
        true => "No other computer is connected. Add one in Wings' Settings, Environments.".into(),
        false => format!("No computer is called {name}. Connected: {}.", names.join(", ")),
    }
}

pub fn list() -> i32 {
    let store = match store() {
        Ok(store) => store,
        Err(e) => return fail(&e),
    };
    if store.computers.is_empty() {
        println!("{}", unknown(&store, ""));
        return 0;
    }
    let checks = store.computers.iter().cloned().map(|computer| {
        let dir = store.dir().to_owned();
        std::thread::spawn(move || ssh::check(&dir, &computer))
    });
    for (computer, check) in store.computers.iter().zip(checks.collect::<Vec<_>>()) {
        println!("{}", row(computer, &check.join().unwrap_or(Ok(()))));
    }
    println!("\n`wings run <computer> '<command>'` runs a command there. `wings copy <file> <computer>:<path>` copies a file, either way.");
    0
}

fn row(computer: &Computer, check: &Result<(), String>) -> String {
    let shell = match computer.family {
        Family::Windows => "commands run in Windows PowerShell 5.1 (no `&&`: use `;` or `if ($?) { }`)",
        Family::Mac | Family::Linux => "commands run in its login shell",
    };
    let folder = computer.start_in.as_deref().unwrap_or("the home folder");
    format!("{}  {}, {shell}, as {}, in {folder}. {}", computer.handle(), computer.os, computer.user, check.as_ref().err().map_or("Connected.", String::as_str))
}

/// A parsed `wings run`: the computer, the folder to begin in, and the command, `None` for standard input.
fn run_args(args: &[String]) -> Option<(&str, Option<&str>, Option<String>)> {
    let (name, rest) = args.split_first()?;
    let (folder, rest) = match rest {
        [flag, folder, rest @ ..] if flag == "--in" => (Some(folder.as_str()), rest),
        rest => (None, rest),
    };
    let rest = rest.strip_prefix(&["--".to_owned()]).unwrap_or(rest);
    if name.starts_with('-') || rest.is_empty() {
        return None;
    }
    // Several words are one command, as `ssh` takes them.
    Some((name, folder, (rest != ["-"]).then(|| rest.join(" "))))
}

pub fn run(args: &[String]) -> i32 {
    let Some((name, folder, command)) = run_args(args) else {
        eprintln!("{RUN_USAGE}");
        return 2;
    };
    let command = command.map_or_else(
        || {
            let mut script = String::new();
            std::io::stdin().read_to_string(&mut script).map(|_| script).map_err(|e| format!("Couldn't read the script: {e}"))
        },
        Ok,
    );
    let ready = command.and_then(|command| {
        let store = store()?;
        let mut computer = store.find(name).ok_or_else(|| unknown(&store, name))?.clone();
        computer.start_in = folder.map(str::to_owned).or(computer.start_in);
        ssh::command(&Keys::of(store.dir()), &computer, &ssh::address(&computer)?, &command).map_err(|e| format!("Couldn't run ssh: {e}"))
    });
    finish(ready)
}

/// `computer:path`, when a computer is called so. A Windows drive's letter isn't one.
fn there<'a>(store: &'a Store, text: &'a str) -> Option<(&'a Computer, &'a str)> {
    let (name, path) = text.split_once(':')?;
    // An empty path is the folder its commands begin in.
    (name.len() > 1 && !name.contains(['/', '\\'])).then(|| store.find(name))?.map(|computer| (computer, if path.is_empty() { "." } else { path }))
}

pub fn copy(args: &[String]) -> i32 {
    let [from, to] = args else {
        eprintln!("{COPY_USAGE}");
        return 2;
    };
    let ready = store().and_then(|store| {
        let (computer, path, local, sending) = match (there(&store, from), there(&store, to)) {
            (None, Some((computer, path))) => (computer, path, from, true),
            (Some((computer, path)), None) => (computer, path, to, false),
            (Some(_), Some(_)) => return Err("Copy to this computer first, then on to the other one.".into()),
            (None, None) => {
                let name = [from, to].into_iter().find_map(|text| text.split_once(':')).map_or("that", |(name, _)| name);
                return Err(unknown(&store, name));
            }
        };
        ssh::copy(&Keys::of(store.dir()), computer, &ssh::address(computer)?, Path::new(local), path, sending).map_err(|e| format!("Couldn't run scp: {e}"))
    });
    finish(ready)
}

/// Becomes `ssh`, so it gets every signal itself: stopping `wings run` ends the connection, and what watches it there ends
/// the command.
#[cfg(unix)]
fn finish(ready: Result<Command, String>) -> i32 {
    match ready {
        Ok(mut command) => fail(&format!("Couldn't run ssh: {}", std::os::unix::process::CommandExt::exec(&mut command))),
        Err(e) => fail(&e),
    }
}

#[cfg(windows)]
fn finish(ready: Result<Command, String>) -> i32 {
    ready.and_then(|command| ssh::run(command).map_err(|e| format!("Couldn't run ssh: {e}"))).unwrap_or_else(|e| fail(&e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        line.split('|').map(str::to_owned).collect()
    }

    #[test]
    fn run_takes_one_command_several_words_or_standard_input() {
        assert_eq!(run_args(&words("gaming-pc|git|status")), Some(("gaming-pc", None, Some("git status".into()))));
        assert_eq!(run_args(&words("gaming-pc|--in|C:\\Projects|--|dir")), Some(("gaming-pc", Some("C:\\Projects"), Some("dir".into()))));
        assert_eq!(run_args(&words("gaming-pc|-")), Some(("gaming-pc", None, None)));
        for bad in ["gaming-pc", "--help", "gaming-pc|--in|C:\\Projects"] {
            assert_eq!(run_args(&words(bad)), None, "{bad}");
        }
    }

    #[test]
    fn only_a_computer_you_added_reads_as_one_in_a_path() {
        let dir = std::env::temp_dir().join(format!("wings-copy-{}", std::process::id()));
        let mut store = Store::load(&dir).unwrap();
        let pc = r#"{"id":"a","name":"Gaming PC","os":"Windows 11","family":"windows","addresses":[],"port":22,"user":"sam","host_key":""}"#;
        store.add(serde_json::from_str(pc).unwrap());
        assert_eq!(there(&store, "gaming-pc:C:\\logs\\a.txt").unwrap().1, "C:\\logs\\a.txt");
        assert_eq!(there(&store, "gaming-pc:").unwrap().1, ".");
        for local in ["C:\\logs", "notes.txt", "./gaming-pc:x", "laptop:x"] {
            assert!(there(&store, local).is_none(), "{local}");
        }
        assert!(row(&store.computers[0], &Ok(())).contains("gaming-pc  Windows 11, commands run in Windows PowerShell"));
    }
}

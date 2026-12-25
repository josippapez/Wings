//! Runs the programs a plugin may exec, with no shell, and finds them on the login shell's PATH.

use std::{
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use serde::Serialize;

use crate::{
    cli_rules::{api_endpoints_ok, az_reaches_azure_devops_only, command_refused, flag_not_taken, git_args_ok, is_unsafe_flag, jq_reads_env, network_path, rule_name},
    manifest::Plugin,
    paths::on_a_drive,
    started::Started,
    unix_tools,
};

/// A program Wings runs itself. On Windows, Wings has no console, so one made for a console would open a window for it.
pub fn quiet(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::os::windows::process::CommandExt::creation_flags(&mut command, CREATE_NO_WINDOW);
    }
    command
}

#[derive(Debug, Serialize)]
pub struct ExecResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

pub(crate) const EXEC_TIMEOUT: Duration = Duration::from_secs(30);
/// Long enough for a browser sign-in (`az login`), short enough that nothing hangs forever.
const EXEC_TIMEOUT_MAX: Duration = Duration::from_secs(300);

pub fn exec_timeout(requested_ms: Option<u64>) -> Duration {
    requested_ms.map_or(EXEC_TIMEOUT, |ms| Duration::from_millis(ms).clamp(Duration::from_secs(1), EXEC_TIMEOUT_MAX))
}
pub(crate) const EXEC_OUTPUT_LIMIT: u64 = 8 * 1024 * 1024;
/// What a plugin's exec rejects with when a program prints more than `EXEC_OUTPUT_LIMIT` bytes to stdout or stderr.
pub const EXEC_OUTPUT_TOO_LARGE: &str = "Output is larger than 8 MB";

/// Gets each output line while the program runs, for prompts like a sign-in code.
pub type OnLine = Arc<dyn Fn(&str) + Send + Sync>;

/// Reads a pipe on its own thread so a chatty program can't block on a full pipe.
/// Returns the text and whether the program printed more than the limit. One byte past it is read to tell.
fn read_pipe(pipe: impl Read + Send + 'static, on_line: Option<OnLine>, overflow: Arc<AtomicBool>) -> JoinHandle<String> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(pipe.take(EXEC_OUTPUT_LIMIT + 1));
        let (mut all, mut line) = (Vec::new(), Vec::new());
        while reader.read_until(b'\n', &mut line).unwrap_or(0) > 0 {
            if let Some(f) = &on_line {
                f(String::from_utf8_lossy(&line).trim_end());
            }
            all.append(&mut line);
        }
        if all.len() as u64 > EXEC_OUTPUT_LIMIT {
            overflow.store(true, Ordering::SeqCst);
        }
        String::from_utf8_lossy(&all).into_owned()
    })
}

/// An exec entry split into its command and, from a trailing `[...]`, the only flags it allows.
pub(crate) fn exec_entry(entry: &str) -> (&str, Option<Vec<&str>>) {
    match entry.split_once('[') {
        Some((command, flags)) => (command, Some(flags.trim_end_matches(']').split_whitespace().collect())),
        None => (entry, None),
    }
}

/// Whether a `permissions.exec` entry covers this call: `gh pr view` allows `gh pr view <url> --json ...`,
/// `az boards work-item update [--id --state]` allows that command with no flags but those two, and `gh pr diff []`
/// allows no flags at all.
pub(crate) fn may_exec(plugin: &Plugin, program: &str, args: &[String]) -> bool {
    entries_allow(&plugin.manifest.permissions.exec, program, args)
}

/// Whether one of `entries`, written as `permissions.exec`'s are, covers `program` with `args`.
pub(crate) fn entries_allow(entries: &[String], program: &str, args: &[String]) -> bool {
    allowing_entry(entries, program, args).is_some()
}

/// The words after the program of the longest of `entries` that covers `program` with `args`.
pub(crate) fn allowing_entry(entries: &[String], program: &str, args: &[String]) -> Option<usize> {
    entries.iter().filter(|entry| {
        let (command, flags) = exec_entry(entry);
        let mut words = command.split_whitespace();
        words.next() == Some(program)
            && words.enumerate().all(|(i, word)| args.get(i).is_some_and(|a| a == word))
            // Exact names only: az would take `--stat` for `--state`, so an abbreviation counts as another flag.
            && flags.is_none_or(|flags| args.iter().filter(|a| a.starts_with('-')).all(|a| flags.contains(&a.split('=').next().unwrap_or(a))))
    })
    .map(|entry| exec_entry(entry).0.split_whitespace().count() - 1)
    .max()
}

/// Runs a command the manifest allows. No shell, so arguments can't smuggle in commands.
pub fn exec(plugin: &Plugin, program: &str, args: &[String], cwd: Option<&Path>, timeout: Duration, on_line: Option<OnLine>) -> Result<ExecResult, String> {
    exec_under(plugin, program, args, cwd, timeout, on_line, None, None)
}

/// `exec` with `CLAUDE_CONFIG_DIR` set to `config_dir`, the Claude Code account a command runs under. The host picks it
/// from an account it knows; a plugin never names the folder. With `on_link`, a link the program opens in a browser goes
/// to `on_link` instead (`Links`); on Windows, which has no `BROWSER` script, it still opens in the browser.
#[allow(clippy::too_many_arguments)]
pub fn exec_under(
    plugin: &Plugin,
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    timeout: Duration,
    on_line: Option<OnLine>,
    config_dir: Option<&Path>,
    on_link: Option<OnLine>,
) -> Result<ExecResult, String> {
    exec_check(plugin, program, args, cwd)?;
    run_with(program, args, cwd, timeout, on_line, config_dir, on_link)
}

/// Where a program opens a link in a browser while `on_link` is listening: `BROWSER` names a script that writes the link to
/// a pipe, which a thread reads and hands to `on_link`. Claude Code's sign-in opens its page this way, so the plugin can show
/// it under the account it signs in instead of in the system browser.
#[cfg(unix)]
struct Links {
    dir: PathBuf,
    /// The pipe's other end, which says the program is done with an empty line.
    stop: std::fs::File,
    reader: Option<JoinHandle<()>>,
}

#[cfg(unix)]
impl Links {
    fn start(on_link: OnLine) -> std::io::Result<Self> {
        use std::os::unix::fs::DirBuilderExt;
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let dir = std::env::temp_dir().join(format!("wings-links-{}-{at}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        // Only this user can reach the pipe or change the script.
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        match Self::listen_in(&dir, on_link) {
            Ok((stop, reader)) => Ok(Links { dir, stop, reader: Some(reader) }),
            Err(error) => {
                let _ = std::fs::remove_dir_all(&dir);
                Err(error)
            }
        }
    }

    /// Makes the pipe and the script in `dir`, and the thread that reads the pipe.
    fn listen_in(dir: &Path, on_link: OnLine) -> std::io::Result<(std::fs::File, JoinHandle<()>)> {
        use std::os::unix::fs::PermissionsExt;
        let pipe = dir.join("links");
        if !Command::new("/usr/bin/mkfifo").arg("-m").arg("600").arg(&pipe).status()?.success() {
            return Err(std::io::Error::other("mkfifo failed"));
        }
        let script = dir.join("open");
        std::fs::write(&script, "#!/bin/sh\nprintf '%s\\n' \"$1\" > \"${0%/*}/links\"\n")?;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700))?;
        // Open to read and write, so opening waits for no writer and the script's write never waits for a reader.
        let read = std::fs::OpenOptions::new().read(true).write(true).open(&pipe)?;
        let stop = read.try_clone()?;
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(read).lines() {
                match line {
                    Ok(line) if !line.is_empty() => on_link(&line),
                    _ => break,
                }
            }
        });
        Ok((stop, reader))
    }

    fn script(&self) -> PathBuf {
        self.dir.join("open")
    }
}

#[cfg(unix)]
impl Drop for Links {
    /// Hands on the links the program opened before it ended, then removes the pipe and the script.
    fn drop(&mut self) {
        use std::io::Write;
        let _ = self.stop.write_all(b"\n");
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Everything `exec` checks before it runs a command in `cwd`.
pub(crate) fn exec_check(plugin: &Plugin, program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), String> {
    if !may_exec(plugin, program, args) {
        return Err(not_allowed(plugin, program, args));
    }
    args_check(plugin, program, args, cwd)
}

/// What a plugin is told when its manifest doesn't list the command.
pub(crate) fn not_allowed(plugin: &Plugin, program: &str, args: &[String]) -> String {
    let sub = args.iter().take_while(|a| !a.starts_with('-')).take(3).cloned().collect::<Vec<_>>().join(" ");
    format!("{} may not run {program} {sub}", plugin.manifest.id)
}

/// The checks of a command's arguments that hold whatever the manifest allows.
pub(crate) fn args_check(plugin: &Plugin, program: &str, args: &[String], cwd: Option<&Path>) -> Result<(), String> {
    let id = &plugin.manifest.id;
    let program = &*rule_name(program, cfg!(windows));
    // First, on the text alone: the checks after it look at the disk.
    if let Some(arg) = network_path(program, args, cwd.and_then(Path::to_str), cfg!(windows)) {
        return Err(format!("{id} may not pass {arg} to {program}: on Windows, a path on another computer sends it your sign-in"));
    }
    command_refused(id, program, args)?;
    if let Some(flag) = args.iter().find(|a| is_unsafe_flag(program, a)) {
        return Err(format!("{id} may not pass {flag} to {program}"));
    }
    if let Some(flag) = flag_not_taken(program, args) {
        return Err(format!("{id} may not pass {flag} to {program} {}", args[0]));
    }
    if program == "az" && !az_reaches_azure_devops_only(args) {
        return Err(format!("{id} may only reach Azure DevOps with az, with its token"));
    }
    if !api_endpoints_ok(program, args) {
        return Err(format!("{id} may only call {program} api with a plain API path"));
    }
    if program == "gh" && jq_reads_env(args) {
        return Err(format!("{id} may not read the environment with --jq"));
    }
    if program == "git" && !git_args_ok(args, cwd) {
        return Err(format!("{id} may only name paths inside the folder git runs in, and fetch no refspec with a destination"));
    }
    Ok(())
}

/// Runs a program once its arguments have been checked.
pub(crate) fn run(program: &str, args: &[String], cwd: Option<&Path>, timeout: Duration, on_line: Option<OnLine>, config_dir: Option<&Path>) -> Result<ExecResult, String> {
    run_with(program, args, cwd, timeout, on_line, config_dir, None)
}

/// `run`, with the links the program opens going to `on_link` (`Links`).
#[cfg_attr(not(unix), allow(unused_variables))]
fn run_with(program: &str, args: &[String], cwd: Option<&Path>, timeout: Duration, on_line: Option<OnLine>, config_dir: Option<&Path>, on_link: Option<OnLine>) -> Result<ExecResult, String> {
    if unix_tools::answers(&rule_name(program, cfg!(windows))) {
        return unix_tools::run(&rule_name(program, true), args, cwd, on_line);
    }
    let mut cmd = command(program, args, cwd)?;
    if let Some(dir) = config_dir {
        cmd.env("CLAUDE_CONFIG_DIR", dir);
    }
    // Dropped as this returns, which hands on the last links before the answer goes.
    #[cfg(unix)]
    let links = on_link.map(Links::start).transpose().map_err(|error| format!("couldn't catch the links {program} opens: {error}"))?;
    #[cfg(unix)]
    if let Some(links) = &links {
        cmd.env("BROWSER", links.script());
    }
    cmd.stdin(Stdio::null());
    let mut started = Started::new(cmd.spawn().map_err(|e| e.to_string())?);
    let child = &mut started.child;
    let overflow = Arc::new(AtomicBool::new(false));
    let out_reader = read_pipe(child.stdout.take().unwrap(), on_line.clone(), overflow.clone());
    let err_reader = read_pipe(child.stderr.take().unwrap(), on_line, overflow.clone());
    let start = Instant::now();
    let status = loop {
        // Checked before the exit status: a program cut off by the closed pipe dies by signal and would look like a failure.
        if overflow.load(Ordering::SeqCst) {
            started.kill();
            let _ = started.child.wait();
            return Err(EXEC_OUTPUT_TOO_LARGE.into());
        }
        if let Some(status) = started.child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if start.elapsed() > timeout {
            started.kill();
            return Err(format!("{program} timed out after {}s", timeout.as_secs()));
        }
        // 2 ms: at 20 ms every exec paid ~22 ms of waiting after the program had already finished (measured on echo: 25 ms -> 3 ms).
        std::thread::sleep(Duration::from_millis(2));
    };
    let (stdout, stderr) = (out_reader.join().unwrap_or_default(), err_reader.join().unwrap_or_default());
    if overflow.load(Ordering::SeqCst) {
        return Err(EXEC_OUTPUT_TOO_LARGE.into());
    }
    Ok(ExecResult { code: status.code(), stdout, stderr })
}

/// The command for a program a plugin runs, once its arguments have been checked, with stdout and stderr piped.
pub(crate) fn command(program: &str, args: &[String], cwd: Option<&Path>) -> Result<Command, String> {
    let rule_name = rule_name(program, cfg!(windows));
    if unix_tools::answers(&rule_name) {
        return Err(format!("{program} doesn't run as a program on Windows"));
    }
    let path = find_program(program).ok_or_else(|| format!("{program} is not installed or not on PATH"))?;
    let mut cmd = quiet(path);
    // The program gets the PATH it was found on: started from the Dock, Wings has only the system's, and what the program
    // runs in turn (Claude Code's hooks calling node, gh's git) would not be found.
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped()).env("PATH", search_path());
    // A plugin's folder, or a branch it fetched and checked out, can hold a folder shaped like a bare repo, whose config
    // runs commands (`diff.external`, `remote.<name>.uploadpack`) when git, or the az, gh and glab that call git, start
    // inside it. git takes this setting only from config a repo can't write, like the command line's.
    cmd.env("GIT_CONFIG_COUNT", "1").env("GIT_CONFIG_KEY_0", "safe.bareRepository").env("GIT_CONFIG_VALUE_0", "explicit");
    // cmd.exe, which runs `claude.cmd` and other scripts, looks for a program in the folder it runs in before PATH, so a
    // project with a `node.exe` in it would run that. This is Windows' own setting against it.
    #[cfg(windows)]
    cmd.env("NoDefaultCurrentDirectoryInExePath", "1");
    if rule_name == "git" {
        // Makes git reject abbreviated options outright, on top of the prefix check above.
        cmd.env("GIT_TEST_DISALLOW_ABBREVIATED_OPTIONS", "1");
    }
    if let Some(dir) = cwd {
        if !dir.is_dir() {
            return Err(format!("{} is not a folder", dir.display()));
        }
        cmd.current_dir(dir);
    }
    Ok(cmd)
}

/// GUI apps don't get the shell's PATH on macOS and Linux, so ask the login shell, until it answers. On Windows it's the
/// PATH as it is saved by now.
pub fn search_path() -> String {
    #[cfg(windows)]
    crate::saved_path::refresh();
    static CACHE: std::sync::Mutex<ShellPath> = std::sync::Mutex::new(ShellPath { found: None, tried: None });
    let inherited = std::env::var("PATH").unwrap_or_default();
    #[cfg(unix)]
    {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        if let Some(path) = CACHE.lock().unwrap().get(Instant::now(), || login_shell_path(&shell, Duration::from_secs(5))) {
            return format!("{path}:{inherited}");
        }
    }
    inherited
}

/// How long a login shell that didn't answer in time waits before it's asked again, so a Try again a little later works.
const SHELL_PATH_RETRY: Duration = Duration::from_secs(10);

/// The login shell's PATH once found. A shell that was too slow, as one can be right after the Mac starts, is asked
/// again after `SHELL_PATH_RETRY` instead of leaving Wings without Homebrew's programs until it restarts.
struct ShellPath {
    found: Option<String>,
    tried: Option<Instant>,
}

impl ShellPath {
    fn get(&mut self, now: Instant, ask: impl FnOnce() -> Option<String>) -> Option<String> {
        if self.found.is_none() && self.tried.is_none_or(|t| now.duration_since(t) >= SHELL_PATH_RETRY) {
            self.tried = Some(now);
            self.found = ask();
        }
        self.found.clone()
    }
}

/// The PATH a login shell sets up, or `None` when that takes longer than `timeout`. A profile that runs
/// something long would otherwise hold up every program lookup. A job the profile starts in the background
/// can keep the output open after the shell exits, so it's read until the closing marker, not to the end.
#[cfg(unix)]
fn login_shell_path(shell: &str, timeout: Duration) -> Option<String> {
    const MARKER: &str = "__WINGS_PATH__";
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &format!("printf '{MARKER}%s{MARKER}' \"$PATH\"")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (mut text, mut chunk) = (Vec::new(), [0u8; 4096]);
        while let Ok(n @ 1..) = stdout.read(&mut chunk) {
            text.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&text);
            let mut parts = text.split(MARKER);
            if let (Some(_), Some(path), Some(_)) = (parts.next(), parts.next(), parts.next()) {
                let _ = tx.send(path.to_string());
                return;
            }
        }
    });
    let path = rx.recv_timeout(timeout).ok();
    let _ = child.kill();
    let _ = child.wait();
    path.filter(|p| !p.is_empty())
}

pub fn find_program(program: &str) -> Option<PathBuf> {
    candidates(program, std::env::split_paths(&search_path()), cfg!(windows)).into_iter().find(|p| p.is_file())
}

/// Where `program` may be, in the order the folders on PATH give. On Windows a folder on PATH that isn't a full path is
/// skipped, since it is one inside whatever folder Wings runs in, and so is a name with a drive, which would replace the folder.
fn candidates(program: &str, path: impl IntoIterator<Item = PathBuf>, windows: bool) -> Vec<PathBuf> {
    if program.contains(['/', '\\']) || windows && program.contains(':') {
        return Vec::new();
    }
    let names: Vec<String> = if windows { vec![format!("{program}.exe"), format!("{program}.cmd")] } else { vec![program.into()] };
    let full = |dir: &PathBuf| !windows || dir.to_str().is_none_or(|dir| on_a_drive(dir) || dir.starts_with(r"\\"));
    path.into_iter().filter(full).flat_map(|dir| names.iter().map(move |n| dir.join(n)).collect::<Vec<_>>()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{loading::load, test_support::plugin};
    use std::fs;

    #[cfg(unix)]
    fn fake_shell(name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("wings-shell-{name}-{}", std::process::id()));
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[test]
    fn a_login_shell_too_slow_at_start_is_asked_again_later() {
        let mut cache = ShellPath { found: None, tried: None };
        let start = Instant::now();
        assert_eq!(cache.get(start, || None), None);
        assert_eq!(cache.get(start + Duration::from_secs(1), || panic!("asked again too soon")), None);
        assert_eq!(cache.get(start + SHELL_PATH_RETRY, || Some("/opt/homebrew/bin".into())).as_deref(), Some("/opt/homebrew/bin"));
        assert_eq!(cache.get(start + SHELL_PATH_RETRY * 4, || panic!("found paths are kept")).as_deref(), Some("/opt/homebrew/bin"));
    }

    #[test]
    #[cfg(unix)]
    fn login_shell_path_gives_up_on_a_slow_profile() {
        let quick = fake_shell("quick", "printf '__WINGS_PATH__/fake/bin__WINGS_PATH__'");
        assert_eq!(login_shell_path(quick.to_str().unwrap(), Duration::from_secs(5)).as_deref(), Some("/fake/bin"));
        // A job left running in the background keeps the output open after the shell is done.
        let background = fake_shell("background", "sleep 30 &\nprintf '__WINGS_PATH__/fake/bin__WINGS_PATH__'");
        let start = Instant::now();
        assert_eq!(login_shell_path(background.to_str().unwrap(), Duration::from_secs(5)).as_deref(), Some("/fake/bin"));
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        let hung = fake_shell("hung", "sleep 30");
        let start = Instant::now();
        assert_eq!(login_shell_path(hung.to_str().unwrap(), Duration::from_millis(300)), None);
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        for path in [quick, background, hung] {
            let _ = fs::remove_file(path);
        }
    }

    #[test]
    fn a_program_on_windows_never_comes_from_the_folder_wings_runs_in() {
        let path = ["", ".", "node_modules/.bin", r"tools\bin", "C:", "C:tools", r"\tools", r"C:\Git\cmd", r"\\nas\tools"].map(PathBuf::from);
        let found = candidates("git", path.clone(), true);
        assert_eq!(found, [r"C:\Git\cmd", r"\\nas\tools"].map(|dir| ["git.exe", "git.cmd"].map(|name| Path::new(dir).join(name))).concat());
        assert_eq!(candidates("git", path.clone(), false).len(), path.len(), "PATH as it is elsewhere");
        for name in ["C:evil", "a/b", r"a\b"] {
            assert!(candidates(name, path.clone(), true).is_empty(), "{name}");
        }
    }

    /// A project can hold a program with the name of one a script runs, and cmd.exe would take that one.
    #[cfg(windows)]
    #[test]
    fn a_script_does_not_run_a_program_from_the_project_folder() {
        let dir = std::env::temp_dir().join(format!("wings-exec-project-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("wings-planted.cmd"), "@echo planted\r\n").unwrap();
        let p = plugin(Path::new("C:\\"), &["cmd"], &[]);
        let out = exec(&p, "cmd", &["/c".into(), "wings-planted".into()], Some(&dir), EXEC_TIMEOUT, None).unwrap();
        assert!(out.code != Some(0) && !out.stdout.contains("planted"), "{out:?}");
        fs::remove_dir_all(&dir).unwrap();
    }

    /// `claude.cmd` and `az.cmd` are read by cmd.exe, which ends a value at a quote and runs what comes after `&`.
    #[cfg(windows)]
    #[test]
    fn a_script_gets_each_argument_as_it_is() {
        let dir = std::env::temp_dir().join(format!("wings-exec-script-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let me = std::env::current_exe().unwrap();
        fs::write(dir.join("wings-said.cmd"), format!("@\"{}\" --exact panes::tests::says_its_arguments %*\r\n", me.display())).unwrap();
        for value in ["plain", "a b", "x\" & echo pwned & \"", "x\"&calc", "%PATH%", "%CMDCMDLINE:~-1%&calc", "50% & 60%", "a^b|c>d<e", "C:\\dir\\", "a b\\", "it's"] {
            let said = dir.join("said.json");
            let mut cmd = quiet(dir.join("wings-said.cmd"));
            let status = cmd.arg(value).env(crate::panes::tests::SAID, &said).stdout(Stdio::null()).stderr(Stdio::null()).status().unwrap();
            let heard: Vec<String> = serde_json::from_str(&fs::read_to_string(&said).unwrap_or_else(|_| panic!("{value}: {status}"))).unwrap();
            assert_eq!(heard, [value]);
            fs::remove_file(&said).unwrap();
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn exec_rejects_output_over_the_limit_without_waiting_for_the_timeout() {
        let p = plugin(Path::new("/tmp"), &["yes", "echo"], &[]);
        let start = Instant::now();
        // `yes` never stops on its own: the host has to cut it off, long before the 30 s timeout.
        let err = exec(&p, "yes", &[], None, EXEC_TIMEOUT, None).unwrap_err();
        assert_eq!(err, EXEC_OUTPUT_TOO_LARGE);
        assert!(start.elapsed() < Duration::from_secs(10), "took {:?}", start.elapsed());
        assert!(exec(&p, "echo", &["fine".into()], None, EXEC_TIMEOUT, None).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn a_command_runs_under_the_account_folder_the_host_gives_it() {
        let p = plugin(Path::new("/tmp"), &["printenv CLAUDE_CONFIG_DIR"], &[]);
        let args = vec!["CLAUDE_CONFIG_DIR".to_string()];
        let out = exec_under(&p, "printenv", &args, None, EXEC_TIMEOUT, None, Some(Path::new("/accounts/work")), None).unwrap();
        assert_eq!(out.stdout, "/accounts/work\n");
    }

    #[test]
    #[cfg(unix)]
    fn a_program_runs_with_the_path_it_was_found_on() {
        let out = command("sh", &["-c".into(), "printf %s \"$PATH\"".into()], None).unwrap().output().unwrap();
        assert_eq!(String::from_utf8(out.stdout).unwrap(), search_path());
    }

    #[test]
    fn exec_needs_the_declared_subcommand() {
        let p = plugin(Path::new("/tmp"), &["echo hi", "git remote get-url"], &[]);
        #[cfg(unix)]
        assert_eq!(exec(&p, "echo", &["hi".into(), "there".into()], None, EXEC_TIMEOUT, None).unwrap().stdout, "hi there\n");
        assert!(exec(&p, "echo", &["bye".into()], None, EXEC_TIMEOUT, None).unwrap_err().contains("may not run echo bye"));
        assert!(exec(&p, "git", &["status".into()], None, EXEC_TIMEOUT, None).unwrap_err().contains("may not run git status"));
        #[cfg(unix)]
        let missing = Path::new("/no/such/folder");
        #[cfg(unix)]
        assert!(exec(&p, "echo", &["hi".into()], Some(missing), EXEC_TIMEOUT, None).unwrap_err().contains("is not a folder"));
    }

    #[test]
    fn git_ignores_a_bare_repo_a_plugin_ships() {
        // A source zip can hold a folder shaped like a bare repo; its config would run a command on `git diff`.
        let dir = std::env::temp_dir().join(format!("wings-bare-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let git = |cwd: &Path, args: &[&str]| assert!(Command::new("git").args(args).current_dir(cwd).output().unwrap().status.success(), "git {args:?}");
        let commit = ["-c", "user.name=t", "-c", "user.email=t@example.com", "commit", "-qm", "x"];
        git(&dir.join("src"), &["init", "-q"]);
        for text in ["a", "b"] {
            fs::write(dir.join("src/f"), text).unwrap();
            git(&dir.join("src"), &["add", "f"]);
            git(&dir.join("src"), &commit);
        }
        git(&dir, &["clone", "-q", "--bare", "src", "repo"]);
        let marker = dir.join("ran");
        // Named with --git-dir: git 2.56 no longer finds a bare repo from inside it, which is what the test guards.
        // git runs it in a shell, which would take Windows' backslashes as escapes.
        git(&dir, &["--git-dir", "repo", "config", "diff.external", &format!("touch {}", marker.display().to_string().replace('\\', "/"))]);
        let p = plugin(&dir, &["git diff"], &[]);
        let _ = exec(&p, "git", &["diff".into(), "HEAD~1".into(), "HEAD".into()], Some(&dir.join("repo")), EXEC_TIMEOUT, None);
        assert!(!marker.exists(), "git ran the shipped repo's diff.external");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exec_flag_lists_are_checked_on_load() {
        let dir = std::env::temp_dir().join(format!("wings-flags-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |entry: &str| {
            fs::write(
                dir.join("wings-plugin.json"),
                serde_json::json!({ "id": "t", "name": "T", "version": "0", "api": 1, "main": "main.js", "permissions": { "exec": [entry] } }).to_string(),
            )
            .unwrap();
            load(&dir)
        };
        assert!(manifest("az boards work-item update [--id --state]").is_ok());
        assert!(manifest("git branch --show-current").is_ok());
        for bad in ["az x [--id", "az x [id]", "az x [] y", "az x [--id] y", "az x [--a] [--b]"] {
            assert!(manifest(bad).is_err(), "{bad}");
        }
        // `[]` is a command that takes no flags: its values pass, any flag is refused.
        let p = manifest("gh pr diff []").unwrap();
        let diff = |extra: &[&str]| -> Vec<String> { ["pr", "diff", "https://github.com/o/r/pull/1"].iter().chain(extra).map(|a| a.to_string()).collect() };
        assert!(may_exec(&p, "gh", &diff(&[])));
        for extra in [&["--patch"][..], &["--name-only"], &["-R", "o/r"], &["--repo=o/r"], &["--"]] {
            assert!(!may_exec(&p, "gh", &diff(extra)), "{extra:?}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exec_only_runs_declared_programs_without_a_shell() {
        let p = plugin(Path::new("/tmp"), &["echo"], &[]);
        #[cfg(unix)]
        let out = exec(&p, "echo", &["hi; rm -rf /".into()], None, EXEC_TIMEOUT, None).unwrap();
        #[cfg(unix)]
        assert_eq!(out.stdout.trim(), "hi; rm -rf /");
        assert!(exec(&p, "ls", &[], None, EXEC_TIMEOUT, None).unwrap_err().contains("may not run"));
        assert!(exec(&p, "/bin/echo", &[], None, EXEC_TIMEOUT, None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn exec_streams_lines_from_both_pipes() {
        let p = plugin(Path::new("/tmp"), &["sh"], &[]);
        let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = lines.clone();
        let on_line: OnLine = Arc::new(move |l| sink.lock().unwrap().push(l.to_string()));
        let out = exec(&p, "sh", &["-c".into(), "echo out; echo err >&2".into()], None, EXEC_TIMEOUT, Some(on_line)).unwrap();
        let mut got = lines.lock().unwrap().clone();
        got.sort();
        assert_eq!(got, ["err", "out"]);
        assert_eq!((out.stdout.as_str(), out.stderr.as_str()), ("out\n", "err\n"));
    }

    /// A link the program opens in a browser goes to `on_link`, all of them before the answer, and not to the system browser:
    /// Claude Code's sign-in opened its page in the system browser, signed in as whoever was there.
    #[cfg(unix)]
    #[test]
    fn exec_hands_the_links_a_program_opens_to_on_link() {
        let p = plugin(Path::new("/tmp"), &["sh"], &[]);
        let links = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = links.clone();
        let on_link: OnLine = Arc::new(move |l| sink.lock().unwrap().push(l.to_string()));
        let script = "\"$BROWSER\" 'https://claude.com/a?x=1&y=2'; \"$BROWSER\" https://claude.com/b; printf %s \"$BROWSER\"";
        let out = exec_under(&p, "sh", &["-c".into(), script.into()], None, EXEC_TIMEOUT, None, None, Some(on_link)).unwrap();
        assert_eq!(out.code, Some(0), "{}", out.stderr);
        assert_eq!(*links.lock().unwrap(), ["https://claude.com/a?x=1&y=2", "https://claude.com/b"]);
        // The pipe and the script are gone once the program is.
        let browser = Path::new(&out.stdout);
        assert!(browser.ends_with("open") && !browser.parent().unwrap().exists(), "{}", out.stdout);
    }

    #[test]
    fn exec_timeout_is_capped() {
        assert_eq!(exec_timeout(None), EXEC_TIMEOUT);
        assert_eq!(exec_timeout(Some(10)), Duration::from_secs(1));
        assert_eq!(exec_timeout(Some(3_600_000)), EXEC_TIMEOUT_MAX);
        #[cfg(unix)]
        let p = plugin(Path::new("/tmp"), &["sleep"], &[]);
        #[cfg(unix)]
        assert!(exec(&p, "sleep", &["5".into()], None, Duration::from_secs(1), None).unwrap_err().contains("timed out"));
    }
}

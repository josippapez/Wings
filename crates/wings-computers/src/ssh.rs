//! Running a command on another computer and copying files to and from it, through the system's own `ssh` and `scp` with
//! Wings' key. Nothing of your SSH config is read, so a rule for `Host *` there can't send these somewhere else.

use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::{self, Seek, Write},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};

use crate::store::{Computer, Family};

/// Long enough for a name on your network to be found; one that is off never is.
const ANSWER: Duration = Duration::from_millis(1500);
/// One of the system's SSH programs. On Windows they are in a folder not every program's PATH has.
pub fn program(name: &str) -> PathBuf {
    #[cfg(windows)]
    {
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let ours = system.join("System32\\OpenSSH").join(format!("{name}.exe"));
        if ours.exists() {
            return ours;
        }
    }
    #[cfg(target_os = "macos")]
    if Path::new("/usr/bin").join(name).exists() {
        return Path::new("/usr/bin").join(name);
    }
    name.into()
}

/// `command` without the console window Windows opens for a program a windowed app starts.
pub fn hidden(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(command, 0x0800_0000);
    command
}

/// PowerShell's `-EncodedCommand`: nothing in the script can be taken for quoting on the way, whatever shell is there.
pub(crate) fn encoded(script: &str) -> String {
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    STANDARD.encode(bytes)
}

/// Text in single quotes for PowerShell, which also takes the curly ones for quotes.
pub(crate) fn powershell_quoted(text: &str) -> String {
    let mut quoted = String::from("'");
    for c in text.chars() {
        quoted.extend(std::iter::repeat_n(c, if matches!(c, '\'' | '\u{2018}'..='\u{201b}') { 2 } else { 1 }));
    }
    quoted + "'"
}

pub(crate) fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Runs its argument in your shell, a login one, so its programs are found as in a terminal there. SSH ends nothing itself
/// when `wings run` is stopped, so a second process watches for that and ends the command with all it started. Where `ps`
/// can't be asked about one process there is none.
const UNIX_RUN: &str =
    "p=$PPID; (ps -p $$ && while ps -p $p; do sleep 1; done && ps -p $$ && kill -TERM -$$) >/dev/null 2>&1 </dev/null & exec \"${SHELL:-/bin/sh}\" -lc \"$0\"";

/// What to start on the computer for `command`, and what to send its input: on Windows the command itself.
fn remote(computer: &Computer, command: &str) -> (String, String) {
    match computer.family {
        Family::Windows => {
            let begin = computer.start_in.as_ref().map(|dir| format!("Set-Location -LiteralPath {} -ErrorAction Stop\n", powershell_quoted(dir)));
            let script = STANDARD.encode(begin.unwrap_or_default() + command);
            let run = encoded(include_str!("scripts/run.ps1"));
            (format!("powershell -NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {run}"), script + "\n")
        }
        Family::Mac | Family::Linux => {
            let begin = computer.start_in.as_ref().map(|dir| format!("cd {} || exit 1\n", sh_quoted(dir)));
            (format!("exec sh -c {} {}", sh_quoted(UNIX_RUN), sh_quoted(&(begin.unwrap_or_default() + command))), String::new())
        }
    }
}

/// The options `ssh` and `scp` share. `hosts` is the file with the host key, which has to be the one there: a computer
/// that answers with another isn't the one you added.
fn options(key: &Path, hosts: &Path, computer: &Computer, checking: &str) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-F", "none", "-i"].map(Into::into).into();
    args.push(key.into());
    // The one for everybody on the computer too: on Windows others there could put a key of their own in it.
    let known = ["UserKnownHostsFile", "GlobalKnownHostsFile"].map(|which| {
        let mut known = OsString::from(format!("{which}=\""));
        known.push(hosts);
        known.push("\"");
        known
    });
    let set = [
        format!("HostKeyAlias={}", computer.alias()),
        format!("StrictHostKeyChecking={checking}"),
        format!("User=\"{}\"", computer.user),
        "HostKeyAlgorithms=ssh-ed25519".into(),
        "IdentitiesOnly=yes".into(),
        "PreferredAuthentications=publickey".into(),
        "BatchMode=yes".into(),
        "ClearAllForwardings=yes".into(),
        "ConnectTimeout=5".into(),
        "ServerAliveInterval=15".into(),
        "LogLevel=ERROR".into(),
    ];
    for option in known.into_iter().chain(set.into_iter().map(Into::into)) {
        args.extend(["-o".into(), option]);
    }
    args
}

/// Where Wings' key and the host keys are.
pub struct Keys {
    pub key: PathBuf,
    pub hosts: PathBuf,
    /// `yes` for a computer you added, `accept-new` to meet one (`by_hand`).
    pub checking: &'static str,
}

impl Keys {
    pub fn of(dir: &Path) -> Keys {
        Keys { key: dir.join("key"), hosts: dir.join("known_hosts"), checking: "yes" }
    }
}

/// Where the computer is now: the address its name on the network leads to, which finds it wherever it moved to, else
/// the one it had. It isn't knocked on first: an SSH server takes connections that say nothing for an attack, and soon
/// answers none at all.
pub fn address(computer: &Computer) -> Result<String, String> {
    let (fixed, names): (Vec<_>, Vec<_>) = computer.addresses.iter().cloned().partition(|address| address.parse::<IpAddr>().is_ok());
    let port = computer.port;
    let tries = names.into_iter().map(|name| {
        let (say, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let mut found: Vec<_> = (name.as_str(), port).to_socket_addrs().into_iter().flatten().collect();
            found.sort_by_key(SocketAddr::is_ipv6);
            let _ = say.send(found.first().map(plain));
        });
        heard
    });
    let until = Instant::now() + ANSWER;
    let named = tries.collect::<Vec<_>>().into_iter().find_map(|heard| heard.recv_timeout(until.saturating_duration_since(Instant::now())).ok().flatten());
    named.or_else(|| fixed.into_iter().next()).ok_or_else(|| no_answer(computer))
}

/// An address as `ssh` takes it. One that only means something on one of this computer's networks says which.
fn plain(at: &SocketAddr) -> String {
    match at {
        SocketAddr::V6(at) if at.scope_id() != 0 => format!("{}%{}", at.ip(), at.scope_id()),
        at => at.ip().to_string(),
    }
}

/// What to say when it doesn't answer.
fn no_answer(computer: &Computer) -> String {
    format!("{} isn't answering. Check that it's on, awake and on the same network as this computer.", computer.name)
}

/// `text` as a program's input: a file nobody else can open, gone once the program is. Not a pipe, which someone would
/// have to stay and fill, so `wings run` can become `ssh` itself.
fn input(text: &str) -> io::Result<Stdio> {
    if text.is_empty() {
        return Ok(Stdio::null());
    }
    let path = std::env::temp_dir().join(format!("wings-{}", crate::encode(crate::random::<12>())));
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    // Deleted as the last one lets go of it.
    #[cfg(windows)]
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0400_0000);
    let mut file = options.open(&path)?;
    #[cfg(unix)]
    std::fs::remove_file(&path)?;
    file.write_all(text.as_bytes())?;
    file.rewind()?;
    Ok(file.into())
}

/// `command` on the computer at `address`, ready to start.
pub fn command(keys: &Keys, computer: &Computer, address: &str, command: &str) -> io::Result<Command> {
    let (run, text) = remote(computer, command);
    let mut ssh = Command::new(program("ssh"));
    ssh.args(options(&keys.key, &keys.hosts, computer, keys.checking)).args(["-T", "-p", &computer.port.to_string(), "--", address, &run]).stdin(input(&text)?);
    hidden(&mut ssh);
    Ok(ssh)
}

/// Starts `command` with a file for its errors, and gives that file to read. Windows' own `ssh` never ends once it has
/// written one to a pipe.
#[cfg(windows)]
fn start(command: &mut Command) -> io::Result<(std::process::Child, std::fs::File)> {
    let path = std::env::temp_dir().join(format!("wings-{}", crate::encode(crate::random::<12>())));
    // Deleted as the last one lets go of it.
    let errors = std::os::windows::fs::OpenOptionsExt::custom_flags(OpenOptions::new().write(true).create_new(true), 0x0400_0000).open(&path)?;
    let read = std::fs::File::open(&path)?;
    Ok((command.stderr(errors).spawn()?, read))
}

/// Runs `command` to its end, passing its errors on as they come, and gives back its exit code.
#[cfg(windows)]
pub fn run(mut command: Command) -> io::Result<i32> {
    let (mut child, mut errors) = start(&mut command)?;
    loop {
        // Asked first, so the last it said is passed on too.
        let ended = child.try_wait()?;
        let _ = io::copy(&mut errors, &mut io::stderr());
        if let Some(status) = ended {
            return Ok(status.code().unwrap_or(1));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(windows)]
fn finished(mut command: Command) -> io::Result<std::process::Output> {
    let (child, mut errors) = start(command.stdout(Stdio::piped()))?;
    let mut out = child.wait_with_output()?;
    io::Read::read_to_end(&mut errors, &mut out.stderr)?;
    Ok(out)
}

#[cfg(not(windows))]
fn finished(mut command: Command) -> io::Result<std::process::Output> {
    command.output()
}

/// Runs `command` and gives back what it printed.
pub fn output(keys: &Keys, computer: &Computer, script: &str) -> Result<String, String> {
    let out = command(keys, computer, &address(computer)?, script).and_then(finished).map_err(|e| format!("Couldn't run ssh: {e}"))?;
    if !out.status.success() {
        return Err(refused(computer, String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Signs in to the computer and out again.
pub fn check(dir: &Path, computer: &Computer) -> Result<(), String> {
    // Before its folder: that one may be gone, and the computer still lets Wings in.
    output(&Keys::of(dir), &Computer { start_in: None, ..computer.clone() }, "exit 0").map(drop)
}

/// Takes `key`, this Wings' own, off the computer, so it lets this one in no more.
pub fn leave(dir: &Path, computer: &Computer, key: &str) -> Result<(), String> {
    let script = match computer.family {
        Family::Windows => include_str!("scripts/close.ps1").replace("{{KEY}}", key),
        Family::Mac | Family::Linux => {
            let keys = "~/.ssh/authorized_keys";
            format!("umask 077; grep -vF {} {keys} > {keys}.wings; cat {keys}.wings > {keys}; rm {keys}.wings", sh_quoted(key))
        }
    };
    output(&Keys::of(dir), &Computer { start_in: None, ..computer.clone() }, &script).map(drop)
}

pub(crate) const NOT_LET_IN: &str = "doesn't let this computer in";

/// What `ssh`'s own words mean here.
fn refused(computer: &Computer, said: &str) -> String {
    if said.contains("Host key verification failed") || said.contains("HOST IDENTIFICATION HAS CHANGED") {
        format!("Something else answers at {}'s address. Remove it and add it again if you reinstalled it.", computer.name)
    } else if said.contains("Permission denied") {
        format!("{} {NOT_LET_IN}. Remove it and add it again.", computer.name)
    } else if said.contains("connect to host") || said.contains("Connection") {
        no_answer(computer)
    } else {
        format!("{}: {said}", computer.name)
    }
}

/// `path` on the computer as `scp` takes it: `start_in` before one that isn't a whole path, and forward slashes on Windows.
fn remote_path(computer: &Computer, path: &str) -> String {
    let windows = computer.family == Family::Windows;
    let path = if windows { path.replace('\\', "/") } else { path.to_owned() };
    let whole = path.starts_with(['/', '~']) || (windows && path.as_bytes().get(1) == Some(&b':'));
    let path = match &computer.start_in {
        Some(dir) if !whole => format!("{}/{path}", if windows { dir.replace('\\', "/") } else { dir.clone() }.trim_end_matches('/')),
        _ => path,
    };
    if windows && path.as_bytes().get(1) == Some(&b':') {
        format!("/{path}")
    } else {
        path
    }
}

/// Copies a file or a folder between `local` and `there` on the computer, ready to start.
pub fn copy(keys: &Keys, computer: &Computer, address: &str, local: &Path, there: &str, to_computer: bool) -> io::Result<Command> {
    let address = if address.contains(':') { format!("[{address}]") } else { address.to_owned() };
    let far: OsString = format!("{address}:{}", remote_path(computer, there)).into();
    // Without a folder before it, a colon in a local name would read as a computer.
    let near = std::path::absolute(local)?.into_os_string();
    let (from, to) = if to_computer { (near, far) } else { (far, near) };
    let mut scp = Command::new(program("scp"));
    scp.args(options(&keys.key, &keys.hosts, computer, keys.checking))
        .args(["-q", "-r", "-P", &computer.port.to_string(), "--"])
        .args([from, to])
        .stdin(Stdio::null());
    hidden(&mut scp);
    Ok(scp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::computer;

    #[test]
    fn a_windows_command_travels_where_no_shell_can_change_it() {
        let pc = Computer { start_in: Some("C:\\It's here".into()), ..computer("a", "Gaming PC") };
        let (run, input) = remote(&pc, "Get-Item \"a b\" | % { $_.Name }\n'ž'");
        assert!(run.bytes().all(|b| b.is_ascii_alphanumeric() || b" -+/=".contains(&b)), "nothing cmd, PowerShell or bash would touch: {run}");
        assert!(run.len() < 8000, "cmd takes at most 8191 characters: {}", run.len());
        let script = String::from_utf8(STANDARD.decode(input.trim()).unwrap()).unwrap();
        assert_eq!(script, "Set-Location -LiteralPath 'C:\\It''s here' -ErrorAction Stop\nGet-Item \"a b\" | % { $_.Name }\n'ž'");
    }

    /// Windows' own `ssh` waited forever once it had said an error to a pipe, so `wings run` froze instead of saying why.
    #[cfg(windows)]
    #[test]
    fn an_error_doesnt_keep_ssh_from_ending() {
        let (say, heard) = mpsc::channel();
        std::thread::spawn(move || {
            let bad = || {
                let mut ssh = Command::new(program("ssh"));
                ssh.args(["-F", "none", "-o", "Nope=1", "host"]).stdin(Stdio::null());
                ssh
            };
            let _ = say.send((run(bad()).unwrap(), finished(bad()).unwrap()));
        });
        let (code, out) = heard.recv_timeout(Duration::from_secs(10)).expect("ssh never ended");
        assert_eq!((code, out.status.code()), (255, Some(255)));
        assert!(String::from_utf8_lossy(&out.stderr).contains("Bad configuration option"), "{out:?}");
    }

    #[test]
    fn a_unix_command_is_one_quoted_argument() {
        let mac = Computer { family: Family::Mac, start_in: Some("/Users/sam/my code".into()), ..computer("a", "Studio") };
        let (run, input) = remote(&mac, "echo 'a  b' && ls");
        assert_eq!(run.strip_prefix(&format!("exec sh -c '{UNIX_RUN}' ")).unwrap(), "'cd '\\''/Users/sam/my code'\\'' || exit 1\necho '\\''a  b'\\'' && ls'");
        assert_eq!(input, "");
    }

    #[test]
    fn an_address_on_one_network_only_says_which() {
        assert_eq!(plain(&"[fe80::1%14]:22".parse().unwrap()), "fe80::1%14");
        assert_eq!(plain(&"192.0.2.7:22".parse().unwrap()), "192.0.2.7");
    }

    #[test]
    fn paths_there_begin_in_its_folder_unless_they_are_whole() {
        let pc = Computer { start_in: Some("C:\\Projects\\".into()), ..computer("a", "Gaming PC") };
        assert_eq!(remote_path(&pc, "out\\model.bin"), "/C:/Projects/out/model.bin");
        assert_eq!(remote_path(&pc, "D:\\data"), "/D:/data");
        let home = computer("a", "Gaming PC");
        assert_eq!(remote_path(&home, "Desktop/a b.txt"), "Desktop/a b.txt");
    }
}

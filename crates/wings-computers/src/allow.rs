//! Letting another computer run commands on this one: Windows' own SSH server, set up once, and that computer's key in
//! the file that says who may sign in. Only on Windows so far.

#[cfg(windows)]
use std::path::Path;

use crate::pair::{Asker, Opened};

/// Whether this computer can let others in.
pub fn possible() -> bool {
    cfg!(windows)
}

/// What a program prints, when it succeeds. Its errors go nowhere: Windows' own `ssh` never ends once it has written one to
/// a pipe.
#[cfg(windows)]
pub(crate) fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = crate::ssh::hidden(std::process::Command::new(program).args(args)).stderr(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The line that lets `key` in, with a name to know it by.
pub(crate) fn key_line(key: &str, id: &str) -> String {
    let id: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    format!("{key} wings-{id}")
}

/// Why this computer couldn't be opened to another, and whether that one's key may be on it all the same.
#[derive(Clone, Debug, PartialEq)]
pub struct NotOpened {
    pub why: String,
    pub let_in: bool,
}

impl<T: Into<String>> From<T> for NotOpened {
    fn from(why: T) -> Self {
        NotOpened { why: why.into(), let_in: false }
    }
}

#[cfg(not(windows))]
pub fn let_in(_: &Asker) -> Result<Opened, NotOpened> {
    Err("Only a Windows PC can be used from other computers so far.".into())
}

#[cfg(not(windows))]
pub fn shut_out(_: &str) -> Result<(), String> {
    Ok(())
}

/// What the scripts that run as administrator share.
#[cfg(windows)]
const STEPS: &str = concat!("function quit($code,$why){exit $code}\n", include_str!("scripts/trust.ps1"));

#[cfg(windows)]
const NOT_TRUSTED: &str =
    "Somebody else on this PC may have changed its SSH folder, C:\\ProgramData\\ssh, so it can't be trusted. Delete that folder, then try again.";

/// Sets this PC up and lets `asker` in, after Windows' own question, and says how it signs in.
#[cfg(windows)]
pub fn let_in(asker: &Asker) -> Result<Opened, NotOpened> {
    let line = key_line(&crate::store::plain_key(&asker.key).ok_or("That computer's key isn't one Windows knows.")?, &asker.id);
    let env = |name: &str| std::env::var(name).unwrap_or_default();
    let (user, domain, computer) = (env("USERNAME"), env("USERDOMAIN"), env("COMPUTERNAME"));
    // `ssh` takes no backslash in a name, and Windows takes a slash for one.
    let user = if domain.eq_ignore_ascii_case(&computer) { user } else { format!("{domain}/{user}") };
    if !crate::store::plain_user(&user) {
        return Err(format!("{user} is a name SSH can't sign in with.").into());
    }
    let admin = admin();
    let script = include_str!("scripts/open.ps1").replace("{{KEY}}", &line);
    match elevated(&format!("{STEPS}$admin=${admin}\n{script}"))? {
        0 => {}
        5 => return Err(NOT_TRUSTED.into()),
        7 => {
            return Err("C:\\ProgramData\\ssh has the settings of an SSH server that isn't running, and Wings didn't make them. If they are yours, start that server. If not, delete the folder. Then try again.".into())
        }
        3 => {
            return Err("Windows couldn't install its SSH server. Add \"OpenSSH Server\" in Windows Settings, System, Optional features, then try again.".into())
        }
        6 => {
            return Err("This PC's SSH server lets people sign in with a password, so it wasn't opened to your network. Set PasswordAuthentication and KbdInteractiveAuthentication to no in C:\\ProgramData\\ssh\\sshd_config and restart it, then try again.".into())
        }
        4 => return Err("This PC's SSH server doesn't start. Look for sshd in Windows' Event Viewer.".into()),
        // It may have stopped after the key was written.
        code => return Err(NotOpened { why: format!("Windows couldn't set this PC up ({code})."), let_in: true }),
    }
    // From here on its key may be on this PC, whatever else goes wrong.
    opened(&line, user, &computer, admin).map_err(|why| NotOpened { why, let_in: true })
}

/// The rest of `let_in`, which needs no administrator: the key in your own file when you are none, and how to sign in.
#[cfg(windows)]
fn opened(line: &str, user: String, computer: &str, admin: bool) -> Result<Opened, String> {
    let config = std::fs::read_to_string(program_data().join("sshd_config")).unwrap_or_default();
    // Windows keeps administrators' keys in one file, which the script wrote, unless the server's settings say otherwise.
    // Everyone else's are in their own folder.
    if !(admin && config.lines().any(|line| line.trim().eq_ignore_ascii_case("Match Group administrators"))) {
        own_keys(|keys| {
            keys.retain(|had| had != line);
            keys.push(line.to_owned());
        })?;
    }
    let setting = |name: &str| config.lines().filter_map(|line| line.trim().split_once(char::is_whitespace)).find(|(key, _)| key.eq_ignore_ascii_case(name));
    let port = setting("Port").and_then(|(_, port)| port.trim().parse().ok()).unwrap_or(22);
    let key = host_key(port)?;
    // Another program here could answer in the server's place. A key of your own in its settings can't be read from here.
    let usual = program_data().join("ssh_host_ed25519_key");
    let named = config.lines().filter_map(|line| line.trim().split_once(char::is_whitespace)).filter(|(name, _)| name.eq_ignore_ascii_case("HostKey"));
    let named: Vec<String> = named.map(|(_, path)| path.trim().trim_matches('"').to_lowercase().replace("__programdata__/ssh/", "")).collect();
    if named.is_empty() || named.iter().any(|path| usual.ends_with(path) || Path::new(path) == Path::new(&usual.to_string_lossy().to_lowercase())) {
        let own = std::fs::read_to_string(program_data().join("wings_host_key.pub")).ok().and_then(|text| crate::store::plain_key(&text));
        let own = own.ok_or("C:\\ProgramData\\ssh has no ssh_host_ed25519_key.pub, so Wings can't tell whether this PC's SSH server is the one that answers.")?;
        if own != key {
            return Err("Something other than this PC's SSH server answers in its place.".into());
        }
    }
    Ok(Opened {
        user,
        port,
        host_key: key,
        os: crate::this_os(),
        family: crate::Family::Windows,
        addresses: std::iter::once(format!("{}.local", computer.to_lowercase())).chain(address()).collect(),
    })
}

/// Takes `key` off this PC, after Windows' own question.
#[cfg(windows)]
pub fn shut_out(key: &str) -> Result<(), String> {
    let key = crate::store::plain_key(key).ok_or("That computer's key isn't one Windows knows.")?;
    own_keys(|keys| keys.retain(|had| !had.contains(&key)))?;
    // Only the administrators' file: with their rights a file of your own could be a link to one of theirs.
    match elevated(&format!("{STEPS}{}", include_str!("scripts/shut_out.ps1").replace("{{KEY}}", &key)))? {
        0 => Ok(()),
        5 => Err(NOT_TRUSTED.into()),
        code => Err(format!("Windows couldn't take its key off this PC ({code}).")),
    }
}

#[cfg(windows)]
fn program_data() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("ProgramData").unwrap_or_else(|| "C:\\ProgramData".into())).join("ssh")
}

/// Whether you are one of this PC's administrators, also while Wings runs without their rights.
#[cfg(windows)]
fn admin() -> bool {
    output("whoami", &["/groups", "/fo", "csv", "/nh"]).is_some_and(|groups| groups.contains("S-1-5-32-544"))
}

/// Changes who may sign in as you, in your own folder. Nothing is written when nothing changed.
#[cfg(windows)]
fn own_keys(change: impl FnOnce(&mut Vec<String>)) -> Result<(), String> {
    let folder = std::path::PathBuf::from(std::env::var_os("USERPROFILE").ok_or("Couldn't find your home folder")?).join(".ssh");
    let file = folder.join("authorized_keys");
    let before: Vec<String> = match std::fs::read_to_string(&file) {
        Ok(text) => text.lines().map(str::to_owned).collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(format!("Couldn't read {}: {e}", file.display())),
    };
    let mut after = before.clone();
    change(&mut after);
    if after == before {
        return Ok(());
    }
    let written = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, after.join("\r\n") + "\r\n"));
    written.map_err(|e| format!("Couldn't write {}: {e}", file.display()))
}

/// The key this PC's SSH server shows, asked of the server itself: its settings may name another file than the usual. `ssh`
/// writes it down as it meets the server, and signs in as nobody. Not `ssh-keyscan`: the one Windows has fails with newer
/// servers.
#[cfg(windows)]
fn host_key(port: u16) -> Result<String, String> {
    let met = std::env::temp_dir().join(format!("wings-{}", crate::encode(crate::random::<12>())));
    let [hosts, everybodys] = ["User", "Global"].map(|whose| format!("{whose}KnownHostsFile=\"{}\"", met.display()));
    let options = [
        hosts.as_str(),
        everybodys.as_str(),
        "StrictHostKeyChecking=accept-new",
        "HostKeyAlgorithms=ssh-ed25519",
        "PreferredAuthentications=none",
        "BatchMode=yes",
        "ConnectTimeout=5",
    ];
    let mut args = vec!["-F", "none", "-T"];
    args.extend(options.iter().flat_map(|option| ["-o", option]));
    let port = port.to_string();
    args.extend(["-p", &port, "127.0.0.1", "exit"]);
    // The server may still be starting.
    for _ in 0..10 {
        output(&crate::ssh::program("ssh").to_string_lossy(), &args);
        let line = std::fs::read_to_string(&met).unwrap_or_default();
        let _ = std::fs::remove_file(&met);
        if let Some(key) = line.split_once(' ').and_then(|(_, key)| crate::store::plain_key(key)) {
            return Ok(key);
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
    }
    Err("This PC's SSH server doesn't answer.".into())
}

/// This PC's address on the network it goes out through. Nothing is sent.
#[cfg(windows)]
fn address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// Runs a PowerShell script as administrator, which Windows asks about, and gives back its exit code. The script goes in
/// the command line, never in a file another program could change before it runs.
#[cfg(windows)]
fn elevated(script: &str) -> Result<u32, String> {
    // Your own folders and variables are yours to change without being asked, so nothing is taken from them.
    let script = crate::ssh::encoded(&format!("$env:PSModulePath=\"$PSHOME\\Modules\"\n$data=[Environment]::GetFolderPath('CommonApplicationData')\n$mark='HKLM:\\SOFTWARE\\Wings SSH'\n{script}"));
    use windows_sys::Win32::{
        Foundation::{CloseHandle, GetLastError, ERROR_CANCELLED},
        System::{
            SystemInformation::GetSystemDirectoryW,
            Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE},
        },
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
            WindowsAndMessaging::SW_HIDE,
        },
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut system = [0u16; 260];
    let length = unsafe { GetSystemDirectoryW(system.as_mut_ptr(), system.len() as u32) } as usize;
    let system = String::from_utf16_lossy(system.get(..length).ok_or("Couldn't find Windows' own folder")?);
    let (verb, file) = (wide("runas"), wide(&format!("{system}\\WindowsPowerShell\\v1.0\\powershell.exe")));
    let args = wide(&format!("-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {script}"));
    let mut run = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(),
        lpFile: file.as_ptr(),
        lpParameters: args.as_ptr(),
        nShow: SW_HIDE,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut run) == 0 {
            return Err(match GetLastError() {
                ERROR_CANCELLED => "Windows asked whether PowerShell may make changes, and the answer was No.".into(),
                code => format!("Windows couldn't start the setup ({code})."),
            });
        }
        let mut code = 1;
        WaitForSingleObject(run.hProcess, INFINITE);
        GetExitCodeProcess(run.hProcess, &mut code);
        CloseHandle(run.hProcess);
        Ok(code)
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::store::tests::{folder, KEY};

    /// The real script as administrator, in a folder of its own and without the service or the firewall. Only where that
    /// asks nobody anything: in a program that is an administrator already. With no modules loaded by themselves, a step that
    /// has no stand-in here fails instead of changing this PC.
    #[test]
    fn a_key_is_let_in_once_and_taken_off_again_and_the_others_stay() {
        if output("net", &["session"]).is_none() {
            return;
        }
        let data = folder("allow");
        let ssh = data.join("ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        let rights = |path: &std::path::Path, change: &[&str]| output("icacls", &[&[path.to_str().unwrap()], change].concat()).unwrap();
        rights(&ssh, &["/inheritance:r", "/grant", "*S-1-5-18:(OI)(CI)F", "/grant", "*S-1-5-32-544:(OI)(CI)F"]);
        // On some PCs what an administrator makes is their own, with rights to it.
        rights(&ssh, &["/remove", output("whoami", &[]).unwrap().trim()]);
        std::fs::write(ssh.join("sshd_config"), "Port 2222\r\nMatch Group administrators\r\n").unwrap();
        // Someone else's key, with no line end after it.
        std::fs::write(ssh.join("administrators_authorized_keys"), "ssh-rsa AAAA someone").unwrap();
        let mark = data.file_name().unwrap().to_string_lossy().into_owned();
        let steps = format!(
            "'Management','Utility','Security'|ForEach-Object{{Import-Module Microsoft.PowerShell.$_}}\n$PSModuleAutoLoadingPreference='None'\n\
             $data={}\n$mark='HKCU:\\Software\\{mark}'\n$admin=$true\n$status='Running'\n$answers='PasswordAuthentication no','KbdInteractiveAuthentication no','ChallengeResponseAuthentication no'\n{STEPS}\nfunction Get-Service{{[pscustomobject]@{{Status=$status}}}}\nfunction Set-Service{{}}\n\
             function Start-Service{{}}\nfunction Set-NetFirewallRule{{}}\nfunction Copy-Item($from,$to){{[IO.File]::WriteAllText($to,\"Port 2222`r`n\")}}\n\
             function Get-NetConnectionProfile{{[pscustomobject]@{{NetworkCategory='Public'}}}}\nfunction Get-NetFirewallPortFilter{{}}\n\
             function Remove-NetFirewallRule{{Remove-Item \"$data\\rule\" -ErrorAction Ignore}}\nfunction sshd.exe{{$answers}}\n\
             function Get-CimInstance($Class){{[pscustomobject]@{{PathName='\"sshd.exe\"';ProcessId=$PID;LocalPath=\"$data\\sam\"}}}}\n\
             function New-NetFirewallRule($LocalPort,$RemoteAddress,$Profile){{\"$LocalPort $RemoteAddress $Profile\"|Out-File \"$data\\rule\"}}\n",
            crate::ssh::powershell_quoted(&data.to_string_lossy())
        );
        let line = key_line(KEY, "lap-top_1");
        let open = steps.clone() + &include_str!("scripts/open.ps1").replace("{{KEY}}", &line);
        let keys = || std::fs::read_to_string(ssh.join("administrators_authorized_keys")).unwrap();
        std::fs::write(ssh.join("ssh_host_ed25519_key.pub"), format!("{KEY} someone@pc\n")).unwrap();
        rights(&ssh, &["/setowner", "*S-1-5-32-544", "/T"]);
        // One that takes passwords, from anybody or only from some, or did when it started, isn't opened to the network, and
        // nobody is let in.
        let first = |step: &str| elevated(&(steps.clone() + step + "\n" + &open[steps.len()..]));
        let config = "Port 2222\r\nMatch Group administrators\r\n";
        let set = |text: &str| std::fs::write(ssh.join("sshd_config"), text).unwrap();
        assert_eq!(first("$answers[0]='PasswordAuthentication yes'"), Ok(6));
        assert_eq!(first("$answers[1]='KbdInteractiveAuthentication yes'"), Ok(6));
        assert_eq!(first("$answers=@()"), Ok(6));
        assert_eq!(first("(Get-Item \"$data\\ssh\\sshd_config\").LastWriteTime=(Get-Date).AddHours(1)"), Ok(6));
        set(&format!("{config}  PasswordAuthentication  yes\r\n"));
        assert_eq!(first(""), Ok(6));
        set(config);
        assert!(keys() == "ssh-rsa AAAA someone" && !data.join("rule").exists());
        // Nor does a file of keys that somebody else made or could write to pass for the administrators', or one in a folder of
        // that kind.
        let file = ssh.join("administrators_authorized_keys");
        for (path, theirs, ours) in [
            (&file, ["/setowner", "*S-1-5-32-545"], ["/setowner", "*S-1-5-32-544"]),
            (&file, ["/grant", "*S-1-5-32-545:M"], ["/remove", "*S-1-5-32-545"]),
            (&ssh, ["/grant", "*S-1-5-11:(OI)(CI)M"], ["/remove", "*S-1-5-11"]),
        ] {
            rights(path, &theirs);
            assert_eq!((first(""), keys().as_str(), data.join("rule").exists()), (Ok(5), "ssh-rsa AAAA someone", false), "{theirs:?}");
            rights(path, &ours);
        }
        rights(&file, &["/grant", "*S-1-5-32-545:R"]);
        for _ in 0..2 {
            assert_eq!(elevated(&open), Ok(0));
            assert_eq!(keys(), format!("ssh-rsa AAAA someone\r\n{KEY} wings-laptop1\r\n"));
        }
        assert!(output("powershell", &["-Command", &format!("Get-Content '{}'", data.join("rule").display())]).unwrap().contains("2222 LocalSubnet Public"));
        let copy = ssh.join("wings_host_key.pub");
        assert_eq!(std::fs::read_to_string(&copy).unwrap(), format!("{KEY} someone@pc\n"));
        let read = rights(&copy, &[]);
        assert!(read.matches(":(").count() == 3 && read.matches(":(R)").count() == 1, "everyone here may read it: {read}");
        let left = rights(&file, &[]);
        assert_eq!(left.matches(":(").count(), 2, "administrators and the system only: {left}");
        assert_eq!(
            std::fs::read_to_string(ssh.join("sshd_config")).unwrap(),
            "Port 2222\r\nMatch Group administrators\r\n",
            "a server that runs stays as it is"
        );
        let shut_out = || elevated(&(steps.clone() + &include_str!("scripts/shut_out.ps1").replace("{{KEY}}", KEY)));
        // The network stays let in for as long as somebody on this PC has let another computer in.
        let sams = data.join("sam").join(".ssh");
        std::fs::create_dir_all(&sams).unwrap();
        std::fs::write(sams.join("authorized_keys"), "ssh-ed25519 AAAA wings-other\r\n").unwrap();
        assert_eq!((shut_out(), data.join("rule").exists()), (Ok(0), true));
        assert_eq!(keys(), "ssh-rsa AAAA someone\r\n");
        std::fs::remove_dir_all(&sams).unwrap();
        assert_eq!((shut_out(), data.join("rule").exists()), (Ok(0), false));
        // Someone who is no administrator is let in through a file of their own, and never as one.
        assert_eq!(elevated(&(steps.clone() + "$admin=$false\n" + &open[steps.len()..])), Ok(0));
        assert_eq!(keys(), "ssh-rsa AAAA someone\r\n");

        // One that doesn't run and that Wings didn't set up isn't started, whatever its rights are now.
        let stopped = steps.clone() + "$status='Stopped'\n" + &open[steps.len()..];
        let without = steps.clone() + "function Get-Service{}\nfunction Add-WindowsCapability{throw 'no'}\n" + include_str!("scripts/open.ps1");
        let settings = || std::fs::read_to_string(ssh.join("sshd_config")).unwrap();
        assert_eq!((elevated(&stopped), elevated(&without), settings().as_str()), (Ok(7), Ok(7), config));
        // One that does takes no passwords before it first starts, and nobody else can write to its folder, also where an
        // empty one of somebody else's was.
        std::fs::remove_dir_all(&ssh).unwrap();
        std::fs::create_dir_all(&ssh).unwrap();
        rights(&ssh, &["/grant", "*S-1-5-11:(OI)(CI)F"]);
        for _ in 0..2 {
            assert_eq!(elevated(&stopped), Ok(0));
            assert_eq!(settings(), "PasswordAuthentication no\r\nChallengeResponseAuthentication no\r\nPort 2222\r\n");
        }
        assert!(keys().contains(KEY));
        let given = rights(&ssh, &[]);
        assert_eq!((given.matches("(F)").count(), given.matches("(RX)").count(), given.matches(":(").count()), (2, 1, 3), "{given}");
        let made = settings();
        set(&(made.clone() + "PasswordAuthentication yes\r\n"));
        assert_eq!(elevated(&stopped), Ok(0), "the first line wins");
        set(&(made + "Match User sam\r\n  PasswordAuthentication yes\r\n"));
        assert_eq!(elevated(&stopped), Ok(6), "it would take them from some");
        set("Port 2222\r\n");
        // Nor is one that somebody else made used, or a file of theirs in it.
        let config = ssh.join("sshd_config");
        rights(&config, &["/setowner", "*S-1-5-32-545"]);
        assert_eq!(elevated(&stopped), Ok(5));
        rights(&config, &["/setowner", "*S-1-5-32-544"]);
        assert_eq!(elevated(&stopped), Ok(7), "what isn't trusted isn't Wings' any more");
        output("reg", &["add", &format!("HKCU\\Software\\{mark}"), "/f"]).unwrap();
        rights(&ssh, &["/setowner", "*S-1-5-32-545"]);
        assert_eq!((elevated(&stopped), shut_out()), (Ok(5), Ok(5)));
        // Windows can't install its server.
        std::fs::remove_dir_all(&ssh).unwrap();
        assert_eq!([elevated(&without), elevated(&without)], [Ok(3), Ok(3)]);
        output("reg", &["delete", &format!("HKCU\\Software\\{mark}"), "/f"]).unwrap();
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn this_pc_knows_its_own_system_and_address() {
        assert!(crate::this_os().starts_with("Windows 1"));
        assert!(address().is_some_and(|address| address.parse::<std::net::Ipv4Addr>().is_ok()));
    }
}

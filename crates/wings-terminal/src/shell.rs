//! The program a pane runs and the environment it gets. Built from the app's own environment, so a pane starts the
//! same whether it runs in Wings or in a terminal host that Wings didn't start itself.

#[cfg(windows)]
use std::path::PathBuf;
use std::{
    ffi::{OsStr, OsString},
    path::Path,
};

use portable_pty::CommandBuilder;

/// Variables the dev host (a Claude Code or Herdr session) would otherwise leak into every pane.
/// `CLAUDE_CODE_CHILD_SESSION`, for one, hides a nested `claude` from `--resume` and the agents list.
fn is_host_session_var(key: &str) -> bool {
    key == "CLAUDECODE"
        || key.starts_with("CLAUDE_CODE_")
        || matches!(
            key,
            "CLAUDE_PID"
                | "CLAUDE_PROJECT_DIR"
                | "CLAUDE_ENV_FILE"
                | "CLAUDE_JOB_DIR"
                | "CLAUDE_EFFORT"
        )
        || key.starts_with("HERDR_")
        || key.starts_with("TERM_PROGRAM")
}

/// This process's environment, minus the dev host's session, plus what Wings tells every pane but its id, which
/// `pane_command` adds: in the terminal host, the host numbers the pane. `claude_config_dir` is the folder of the
/// Claude Code account the pane's project uses; without one the pane keeps the app's own, the default account.
pub fn pane_env(claude_config_dir: Option<&Path>) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(key, _)| !key.to_str().is_some_and(is_host_session_var))
        .collect();
    for (key, value) in [
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("TERM_PROGRAM", "Wings"),
        ("WINGS_ENV", "1"),
    ] {
        set(&mut env, key, OsStr::new(value));
    }
    if let Some(dir) = claude_config_dir {
        set(&mut env, "CLAUDE_CONFIG_DIR", dir.as_os_str());
    }
    env
}

fn set(env: &mut Vec<(OsString, OsString)>, key: &str, value: &OsStr) {
    env.retain(|(k, _)| k != key);
    env.push((key.into(), value.into()));
}

/// The user's login shell in `cwd`, with `env` and the pane's id as its whole environment, so their PATH and profile
/// load as in any terminal. On Windows it's PowerShell (`windows_shell`).
pub fn pane_command(
    cwd: &Path,
    env: impl IntoIterator<Item = (OsString, OsString)>,
    pane_id: &str,
) -> CommandBuilder {
    let env: Vec<_> = env.into_iter().collect();
    #[cfg(not(windows))]
    let mut cmd = CommandBuilder::new_default_prog();
    #[cfg(windows)]
    let mut cmd = windows_shell(&env);
    cmd.env_clear();
    for (key, value) in env {
        cmd.env(key, value);
    }
    cmd.env("WINGS_PANE_ID", pane_id);
    cmd.cwd(cwd);
    cmd
}

/// PowerShell 7 or else the Windows PowerShell that comes with Windows. Without either, the default program is left
/// to portable-pty, which runs `%ComSpec%`.
#[cfg(windows)]
fn windows_shell(env: &[(OsString, OsString)]) -> CommandBuilder {
    // Not `exists`: the Store's `pwsh.exe` in `WindowsApps` is an app execution alias, a link only `CreateProcessW`
    // follows. Windows Terminal starts it by that path too.
    match powershell(env, |path| path.symlink_metadata().is_ok()) {
        Some(program) => {
            let mut cmd = CommandBuilder::new(program);
            // The command runs after the profile, so it wraps the prompt the profile set.
            cmd.args(["-NoLogo", "-NoExit", "-Command", REPORT_FOLDER]);
            cmd
        }
        None => CommandBuilder::new_default_prog(),
    }
}

/// Has the prompt report the folder the shell is in (OSC 9;9, as Windows Terminal's prompts do), which Windows can't
/// read off the process: `cd` doesn't move it. The user's prompt, Oh My Posh's or Starship's say, is called first, so it
/// still sees how the last command ended in `$?`. No `"`, so nothing needs quoting.
#[cfg(windows)]
const REPORT_FOLDER: &str = "$global:__wingsPrompt = $function:prompt; function global:prompt { \
    $shown = & $global:__wingsPrompt; \
    $at = $executionContext.SessionState.Path.CurrentLocation; \
    if ($at.Provider.Name -eq 'FileSystem') { \
        [string][char]27 + ']9;9;' + [char]34 + $at.ProviderPath + [char]34 + [char]27 + '\\' + $shown \
    } else { $shown } }";

#[cfg(windows)]
fn powershell(env: &[(OsString, OsString)], exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    // Windows' variable names ignore case, so it is `Path` as often as `PATH`. The last one is the pane's.
    let var = |name: &str| {
        env.iter()
            .rev()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value)
    };
    let on_path = var("PATH")
        .into_iter()
        .flat_map(std::env::split_paths)
        // A relative entry would run whatever `pwsh.exe` the project's folder holds.
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join("pwsh.exe"));
    let installed = var("ProgramFiles").map(|dir| Path::new(dir).join(r"PowerShell\7\pwsh.exe"));
    let built_in = var("SystemRoot")
        .map(|dir| Path::new(dir).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"));
    on_path
        .chain(installed)
        .chain(built_in)
        .find(|path| exists(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrubs_only_host_session_vars() {
        assert!(is_host_session_var("CLAUDE_CODE_CHILD_SESSION"));
        assert!(is_host_session_var("CLAUDECODE"));
        assert!(is_host_session_var("HERDR_PANE_ID"));
        assert!(!is_host_session_var("CLAUDE_CONFIG_DIR"));
        assert!(!is_host_session_var("PATH"));
    }

    #[test]
    fn a_project_account_replaces_the_apps_own_claude_config_dir() {
        let value = |env: &[(OsString, OsString)]| {
            env.iter()
                .filter(|(k, _)| k == "CLAUDE_CONFIG_DIR")
                .map(|(_, v)| v.clone())
                .collect::<Vec<_>>()
        };
        let account = Path::new("/home/me/.claude-work");
        assert_eq!(
            value(&pane_env(Some(account))),
            [OsString::from(account)],
            "once, whatever the app itself runs under"
        );
        assert!(pane_env(Some(account))
            .iter()
            .any(|(k, v)| k == "TERM_PROGRAM" && v == "Wings"));
        // Without an account the pane gets what the app has, the default account.
        assert_eq!(
            value(&pane_env(None)),
            std::env::var_os("CLAUDE_CONFIG_DIR")
                .into_iter()
                .collect::<Vec<_>>()
        );
    }

    /// What only Windows can show: the wrapped prompt reports the folder, and the one it wraps still sees `$?`.
    #[cfg(windows)]
    #[test]
    fn the_prompt_reports_the_folder_and_keeps_yours() {
        let yours = "function global:prompt { if ($?) { 'ok> ' } else { 'failed> ' } }";
        let script = format!("{yours}; {REPORT_FOLDER}; Set-Location $env:SystemRoot; Get-Item nothing-here -ErrorAction SilentlyContinue; prompt");
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            send.send(std::process::Command::new("powershell").args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", &script]).output())
        });
        let out = receive.recv_timeout(std::time::Duration::from_secs(60)).expect("PowerShell ended").unwrap();
        let shown = String::from_utf8_lossy(&out.stdout);
        let folder = std::env::var("SystemRoot").unwrap();
        assert!(shown.to_lowercase().contains(&format!("\u{1b}]9;9;\"{}\"\u{1b}\\", folder.to_lowercase())), "{shown:?}");
        assert!(shown.contains("failed> "), "{shown:?}");
    }

    #[cfg(windows)]
    #[test]
    fn powershell_7_comes_first_then_the_one_windows_ships() {
        let env: Vec<(OsString, OsString)> = [
            ("Path", r".;C:\tools;C:\other"),
            ("ProgramFiles", r"C:\Program Files"),
            ("SystemRoot", r"C:\Windows"),
        ]
        .map(|(key, value)| (key.into(), value.into()))
        .into();
        let found = |there: &[&str]| {
            powershell(&env, |path| {
                there.iter().any(|there| path == Path::new(there))
            })
        };
        let on_path = r"C:\other\pwsh.exe";
        let installed = r"C:\Program Files\PowerShell\7\pwsh.exe";
        let built_in = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
        assert_eq!(found(&[built_in, installed, on_path]), Some(on_path.into()));
        assert_eq!(found(&[built_in, installed]), Some(installed.into()));
        assert_eq!(
            found(&[built_in, r".\pwsh.exe"]),
            Some(built_in.into()),
            "never one from the current folder"
        );
        assert_eq!(found(&[]), None);
    }
}

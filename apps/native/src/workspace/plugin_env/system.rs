use std::{
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

use async_channel::Sender;
use wings_spaces::claude_accounts::{self, AuthStatus};

use super::UiEvent;

/// What the system does for a plugin: open a URL, show a notification. Faked in tests, which must not open anything.
pub(in crate::workspace) trait System: Send + Sync + 'static {
    fn open_url(&self, url: &str) -> Result<(), String>;
    /// Opens `file` in its default app (`reveal` false) or shows it selected in the file manager (`reveal` true).
    fn open_local_file(&self, file: &std::path::Path, reveal: bool) -> Result<(), String>;
    /// `pane` is where a click on the notification goes.
    fn notify(&self, title: &str, body: &str, pane: Option<String>) -> Result<(), String>;
    /// Makes a named Claude Code account's folder and gives it its share of the default account's setup (unless that is
    /// off), as the desktop's `prepare_claude_account`. The terminal starts all the same if sharing fails.
    fn prepare_claude_account(&self, name: &str) -> Result<(), String>;
    /// Turns on or off that a named account uses the default account's setup (`claude_accounts::set_shared_setup`).
    fn share_claude_setup(&self, name: &str, on: bool) -> Result<(), String>;
    /// Wings in a named account's Claude Code unless you disconnected it or it is there already, as the desktop's
    /// `connect_claude_account_if_needed`. Logged when it fails: the account is used all the same.
    fn connect_claude_account(&self, name: &str);
    /// What `claude auth status` says for an account, `None` being the default one.
    fn claude_auth(&self, name: Option<&str>) -> AuthStatus;
}

/// The real system. In the app's bundle a notification is the app's own, so macOS shows Wings' name and icon and a
/// click opens Wings. A bare binary has no bundle to post notifications from (`UNUserNotificationCenter` needs one), so
/// there a notification is `osascript`'s `display notification`, which any process may use but macOS credits to Script
/// Editor. The title and body go in as the script's arguments, never in its text, so nothing a plugin writes is read as
/// script.
pub(super) struct Os {
    /// The socket Claude Code's config points at, and the app's state beside which the disconnected marker is, as the
    /// app's `Config` has them. Without a socket Claude Code is left alone.
    pub(super) socket: Option<PathBuf>,
    pub(super) state: Option<PathBuf>,
    /// The window's events, to post notifications through when the app runs from its bundle, and on Windows to open things.
    pub(super) bundle: Option<Sender<UiEvent>>,
}

/// Whether the system takes notifications as the app's own. macOS does from an app that runs from its bundle: gpui posts
/// none outside one, and this is the check it makes. Windows does once the app has told its identity (`main.rs`).
#[cfg(target_os = "macos")]
pub(super) fn in_bundle() -> bool {
    objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some()
}

#[cfg(not(target_os = "macos"))]
pub(super) fn in_bundle() -> bool {
    cfg!(windows)
}

fn succeeded(what: &str, result: std::io::Result<std::process::ExitStatus>) -> Result<(), String> {
    match result {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(format!("{what} failed ({status})")),
        Err(error) => Err(format!("{what} isn't available: {error}")),
    }
}

impl Os {
    /// Has gpui open something: on Windows that is a call of the shell's, no program, and gpui makes it off this thread.
    fn open_on_window(&self, open: impl FnOnce(&mut gpui::App) + Send + 'static) -> Result<(), String> {
        let sent = self.bundle.as_ref().map(|events| events.try_send(UiEvent::RunQuietly(Box::new(move |_, _, cx| open(cx)))));
        sent.is_some_and(|sent| sent.is_ok()).then_some(()).ok_or_else(|| "The Wings window is closed or busy".into())
    }
}

impl System for Os {
    fn open_local_file(&self, file: &std::path::Path, reveal: bool) -> Result<(), String> {
        if cfg!(windows) {
            let file = file.to_owned();
            return self.open_on_window(move |cx| if reveal { cx.reveal_path(&file) } else { cx.open_with_system(&file) });
        }
        let mut command = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
        if reveal && cfg!(target_os = "macos") {
            command.arg("-R");
        }
        // Linux has no way to select a file: its folder opens instead.
        let target = match file.parent() {
            Some(folder) if reveal && !cfg!(target_os = "macos") => folder,
            _ => file,
        };
        command.arg(target);
        let mut child = command.spawn().map_err(|error| format!("Couldn't open {}: {error}", file.display()))?;
        // Waited for off this thread, so it leaves no zombie.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    fn open_url(&self, url: &str) -> Result<(), String> {
        if cfg!(windows) {
            // The call that opens an address runs programs and opens folders too, so it only ever gets an address.
            let url = wings_plugins::fetch::web_address(url).ok_or_else(|| format!("{url} isn't a web address"))?;
            return self.open_on_window(move |cx| cx.open_url(&url));
        }
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        succeeded(opener, Command::new(opener).arg(url).status())
    }

    fn notify(&self, title: &str, body: &str, pane: Option<String>) -> Result<(), String> {
        if let Some(events) = &self.bundle {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let notification = gpui::SystemNotification {
                // A tag of its own, so it never replaces an earlier one still in Notification Center.
                tag: format!(
                    "{}.{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                )
                .into(),
                title: title.to_owned().into(),
                body: body.to_owned().into(),
                actions: Vec::new(),
            };
            return events
                .try_send(UiEvent::SystemNotification { notification, pane })
                .map_err(|_| "The Wings window is closed or busy".into());
        }
        if cfg!(target_os = "macos") {
            succeeded(
                "osascript",
                Command::new("osascript")
                    .args([
                        "-e",
                        "on run argv",
                        "-e",
                        "display notification (item 2 of argv) with title (item 1 of argv)",
                        "-e",
                        "end run",
                    ])
                    .args([title, body])
                    .status(),
            )
        } else {
            succeeded(
                "notify-send",
                Command::new("notify-send").args([title, body]).status(),
            )
        }
    }

    fn prepare_claude_account(&self, name: &str) -> Result<(), String> {
        claude_accounts::create_dir(name).map_err(|error| error.to_string())?;
        if let Err(error) = claude_accounts::sync_shared_setup(name) {
            eprintln!("[claude] couldn't share the default account's setup with {name}: {error}");
        }
        claude_accounts::SettingsWatcher::resync_all();
        Ok(())
    }

    fn share_claude_setup(&self, name: &str, on: bool) -> Result<(), String> {
        claude_accounts::create_dir(name).map_err(|error| error.to_string())?;
        let shared = claude_accounts::set_shared_setup(name, on);
        claude_accounts::SettingsWatcher::resync_all();
        shared
    }

    fn connect_claude_account(&self, name: &str) {
        if let Some(socket) = &self.socket {
            crate::workspace::claude::connect_account(socket, self.state.as_deref(), name);
        }
    }

    /// Half a second, from `claude`; the answer is on stdout whatever the exit code, which is 1 when signed out. Not
    /// signed in when `claude` can't run.
    fn claude_auth(&self, name: Option<&str>) -> AuthStatus {
        let Some(claude) = wings_plugins::exec::find_program("claude") else {
            return AuthStatus::default();
        };
        let mut command = wings_plugins::exec::quiet(claude);
        if let Some(name) = name {
            command.env("CLAUDE_CONFIG_DIR", claude_accounts::dir(Some(name)));
        }
        let out = command
            .args(["auth", "status"])
            .stdin(std::process::Stdio::null())
            .output();
        out.map(|out| claude_accounts::read_auth_status(&String::from_utf8_lossy(&out.stdout)))
            .unwrap_or_default()
    }
}

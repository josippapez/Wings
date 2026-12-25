//! What the controls do: the calls to Wings, and loading the accounts again afterwards.

use wings_plugin::paths;
use crate::{
    accounts::{Project, account_label, load, name_problem},
    state::{Action, Note, with},
};
use serde_json::{Value, json};
use std::future::Future;
use wings_plugin::{
    host::{self, Pending},
    messages,
    task::SingleFlight,
};

/// A project's account changed, or an account was added: the other page loads the list again.
pub const CHANGED: &str = "accounts-changed";

/// The sidebar signed out the account named in the payload (null: the default), so main doesn't tell you about it.
pub const SIGNED_OUT: &str = "account-signed-out";

/// The picker can't hold "no name", so the default account is this. It isn't a valid account name.
pub const DEFAULT: &str = "~default";

thread_local! {
    static RELOAD: SingleFlight = SingleFlight::new(refresh);
}

async fn refresh() {
    let loaded = load().await;
    with(|s| match loaded {
        Ok(data) => {
            s.data = Some(data);
            s.error = None;
        }
        Err(error) => s.error = Some(error),
    });
}

/// Loads the accounts and projects, once at a time however often it is asked.
pub fn reload() -> impl Future<Output = ()> {
    RELOAD.with(SingleFlight::call)
}

/// Reloads the list after a change and tells the other page to.
async fn changed() {
    reload().await;
    messages::tell(CHANGED, &Value::Null);
}

/// Runs `work` as the action `key`, which is busy meanwhile and keeps why it failed. Whether it worked.
pub async fn act(key: &str, work: impl Future<Output = Result<(), String>>) -> bool {
    with(|s| s.actions.insert(key.to_owned(), Action { busy: true, error: None }));
    let result = work.await;
    let worked = result.is_ok();
    with(|s| s.actions.insert(key.to_owned(), Action { busy: false, error: result.err() }));
    worked
}

/// `wings.openPane`. `account` absent runs the terminal under the project's account, `Some(None)` under the default
/// account and `Some(Some(name))` under that one.
fn open_pane(command: &str, cwd: &str, account: Option<Option<&str>>) -> Pending<Result<Value, String>> {
    let mut params = json!({ "command": command, "args": [], "cwd": cwd, "placement": "tab" });
    if let Some(account) = account {
        params["claudeAccount"] = account.into();
    }
    host::call("openPane", params)
}

fn set_account(project: &str, name: Option<&str>) -> Pending<Result<Value, String>> {
    host::call("setClaudeAccount", json!({ "projectId": project, "name": name }))
}

/// Gives `project` the account in the picker's `value`.
pub async fn pick(project: Project, value: String) {
    let (data, picked, busy) = with(|s| (s.data.clone(), s.picked.clone(), s.action("swap").busy));
    let Some(data) = data.filter(|_| !busy) else { return };
    let Some(account) = data.accounts.iter().find(|a| a.name.as_deref().unwrap_or(DEFAULT) == value) else { return };
    let shown = picked.unwrap_or_else(|| data.account_of(&project.id).map(str::to_owned));
    if account.name == shown {
        return;
    }
    with(|s| s.picked = Some(account.name.clone()));
    let worked = act("swap", async {
        set_account(&project.id, account.name.as_deref()).await?;
        changed().await;
        Ok(())
    })
    .await;
    with(|s| {
        s.picked = None;
        s.note = worked.then(|| Note { added: false, label: account_label(account) });
    });
}

/// Opens `claude` in a new terminal in the project, under the project's account.
pub async fn open_claude(project: Project) {
    act("open", async { open_pane("claude", &project.path, None).await.map(drop) }).await;
}

/// Opens `claude` in a new terminal in the project as the account named `name` (none: the default), and leaves the
/// project's own account as it is.
pub async fn start_claude(project: Project, name: Option<String>) {
    with(|s| s.starting = Some(name.clone().unwrap_or_default()));
    act("start", async { open_pane("claude", &project.path, Some(name.as_deref())).await.map(drop) }).await;
}

/// Turns on or off that the named account uses the default account's setup.
pub async fn share_setup(name: String, on: bool) {
    with(|s| s.shares.insert(name.clone(), on));
    act(&format!("share:{name}"), async {
        host::call("shareClaudeSetup", json!({ "name": name, "on": on })).await?;
        changed().await;
        Ok(())
    })
    .await;
    with(|s| s.shares.remove(&name));
}

/// How long the browser sign-in may take, the most Wings lets a program wait.
const SIGN_IN_MS: u32 = 300_000;

/// What `claude auth` printed last, for why it didn't finish, else `otherwise`.
fn why_not(out: &Value, otherwise: &str) -> String {
    ["stderr", "stdout"]
        .iter()
        .find_map(|key| out[key].as_str()?.lines().rev().find(|line| !line.trim().is_empty()).map(|line| line.trim().to_owned()))
        .unwrap_or_else(|| otherwise.into())
}

/// Runs `claude auth login` as the account (none: the default) in `cwd`, a project's folder. Claude Code opens the
/// browser itself and ends once you have signed in; the accounts are loaded again then, so the account shows as signed in.
pub async fn sign_in(key: String, name: Option<String>, cwd: String) {
    act(&key, async {
        let account = host::Account::picked(None, name.as_deref());
        let out = host::exec_as(&account, &cwd, "claude", &["auth", "login"], Some(SIGN_IN_MS)).await?;
        if out["code"] != 0 {
            return Err(why_not(&out, "Claude Code didn't finish signing in"));
        }
        changed().await;
        Ok(())
    })
    .await;
}

/// The key of the action that signs out the account named `name` (none: the default).
pub fn sign_out_key(name: Option<&str>) -> String {
    format!("signout:{}", name.unwrap_or(DEFAULT))
}

/// Runs `claude auth logout` as the account (none: the default) in `cwd`, a project's folder, and loads the accounts
/// again, so it shows as not signed in with its Sign in button. Main hears it first, so it doesn't send a notification
/// about an account you signed out yourself.
pub async fn sign_out(name: Option<String>, cwd: String) {
    let worked = act(&sign_out_key(name.as_deref()), async {
        let account = host::Account::picked(None, name.as_deref());
        let out = host::exec_as(&account, &cwd, "claude", &["auth", "logout"], None).await?;
        if out["code"] != 0 {
            return Err(why_not(&out, "Claude Code didn't sign out"));
        }
        messages::tell(SIGNED_OUT, &json!(name));
        changed().await;
        Ok(())
    })
    .await;
    if worked {
        with(|s| s.signing_out = None);
    }
}

/// The key of the action that removes the account named `name`.
pub fn remove_key(name: &str) -> String {
    format!("remove:{name}")
}

/// Removes the named account: each project set to it goes back to the default account, then its folder, `dir` as Wings
/// listed it, goes to the Trash with its sign-in, settings and history, so it can still be put back from there. A
/// folder that isn't `~/.claude-<name>` is refused, so the default account's or anything else is never moved.
pub async fn remove_account(name: String, dir: String) {
    let worked = act(&remove_key(&name), async {
        if !paths::is_absolute(&dir) || paths::parent(&dir).is_none() || paths::name(&dir) != format!(".claude-{name}") {
            return Err(format!("Wings didn't list {name}'s folder as ~/.claude-{name}, so it was left alone."));
        }
        let projects: Vec<String> = with(|s| s.data.as_ref().map(|data| data.assigned.iter().filter(|(_, n)| **n == name).map(|(id, _)| id.clone()).collect()))
            .unwrap_or_default();
        // A stock Windows has no `trash` to run: there the folder goes first, so a failure changes nothing.
        let windows = paths::is_windows(&dir);
        if windows {
            trash(&dir).await.map_err(|why| format!("Couldn't move {dir} to the Recycle Bin ({why}). Delete the folder yourself to remove the account."))?;
        }
        for project in projects {
            set_account(&project, None).await?;
        }
        if !windows {
            trash(&dir).await?;
        }
        changed().await;
        Ok(())
    })
    .await;
    if worked {
        with(|s| s.removing = None);
    }
}

async fn trash(dir: &str) -> Result<(), String> {
    let out = host::exec("trash", &[dir]).await?;
    if out["code"] == 0 {
        return Ok(());
    }
    changed().await;
    Err(why_not(&out, "The account's folder couldn't be moved to the Trash"))
}

/// Closes the form that adds an account, empty.
pub fn close_form() {
    with(|s| {
        s.adding = false;
        s.name.clear();
        s.submitted = false;
        s.actions.remove("add");
    });
}

/// Gives the project a new account of the typed name and opens Claude in a new terminal there to sign in.
pub async fn add_account(project: Project) {
    let (name, data) = with(|s| {
        s.submitted = true;
        (s.name.clone(), s.data.clone())
    });
    let Some(data) = data else { return };
    if name.is_empty() || name_problem(&name, &data.accounts).is_some() {
        return;
    }
    act("add", async {
        set_account(&project.id, Some(&name)).await?;
        changed().await;
        with(|s| s.note = Some(Note { added: true, label: name.clone() }));
        close_form();
        open_pane("claude", &project.path, None).await.map(drop)
    })
    .await;
}

//! Signing in again from the chat. Claude Code runs here in stream-json mode, where its own `/login` can't run ("/login
//! isn't available in this environment"), so `/login` and the Sign in button on its "Not logged in" error run
//! `claude auth login` for the chat's account instead: Claude Code opens the browser itself and ends once you have
//! signed in. The chat then starts Claude Code again and sends the message that was refused.

use wings_plugin::{
    format::{MONTHS, iso_of},
    host, local_time, task,
    ui::{Node, button, muted, notice, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    fork::Launch,
    session::Item,
};

/// How long the browser sign-in may take, the most Wings lets a program wait.
const WAIT_MS: u32 = 300_000;

/// A sign-in the chat started: running, or why the last one failed.
#[derive(Default)]
pub struct SignIn {
    pub busy: bool,
    pub error: Option<String>,
    /// It signs in again before the login ends (`renew`).
    renewing: bool,
    /// The login's end you signed in again for, which a Claude Code started before that still says.
    renewed: Option<f64>,
}

/// Whether what Claude Code said is that nobody is signed in: "Not logged in · Please run /login", "Invalid API key ·
/// Please run /login".
pub fn needed(said: &str) -> bool {
    said.contains("Please run /login") || said.contains("Not logged in")
}

/// A line of the end of what `claude auth login` printed.
fn last_line(out: &serde_json::Value) -> Option<String> {
    ["stderr", "stdout"].iter().find_map(|key| out[key].as_str()?.lines().rev().find(|line| !line.trim().is_empty()).map(|line| line.trim().to_owned()))
}

/// Signs in to the chat's account in the browser, then goes on. One at a time.
pub fn start() {
    sign_in(false, go_on);
}

/// Signs in again before the login ends. Claude Code runs on: its turn isn't cut, and it reads the new login itself.
fn renew() {
    let ends = chat::with(|c| c.session.login_ends);
    sign_in(true, move || chat::with(|c| c.signin.renewed = ends));
}

fn sign_in(renewing: bool, done: impl FnOnce() + 'static) {
    let started = chat::with(|c| {
        if c.signin.busy {
            return None;
        }
        c.signin = SignIn { busy: true, error: None, renewing, renewed: c.signin.renewed };
        Some((chat::account(c, c.session.id.as_deref()), c.cwd.clone(), chat::link_account(c)))
    });
    let Some((account, cwd, opens_under)) = started else { return };
    task::spawn(async move {
        // Claude Code's sign-in page opens in a tab beside the chat, signed in to claude.ai as the chat's account, not in the
        // system browser, signed in as whoever is there.
        let open = move |link: &str| crate::artifact::open_authorize(link, opens_under.clone());
        let result = match host::exec_as_opening(&account, &cwd, "claude", &["auth", "login"], Some(WAIT_MS), open).await {
            Ok(out) if out["code"] == 0 => Ok(()),
            Ok(out) => Err(last_line(&out).unwrap_or_else(|| "Claude Code didn't finish signing in".into())),
            Err(error) => Err(error),
        };
        let signed_in = result.is_ok();
        chat::with(|c| (c.signin.busy, c.signin.error) = (false, result.err()));
        if signed_in {
            done();
        }
    });
}

/// Starts Claude Code again in the tab, which now finds the sign-in. The session goes on when Claude Code has answered in
/// it (a refused first message leaves no transcript to resume), and the message it refused is sent again.
fn go_on() {
    let (resume, refused) = chat::with(|c| {
        let items = &c.session.items;
        let answered = items.iter().any(|item| !matches!(item, Item::User(_) | Item::UserImages(..) | Item::Error(_) | Item::Notice(_) | Item::Divider(_)));
        let refused = items.iter().rev().find(|item| !matches!(item, Item::Error(_) | Item::Notice(_))).and_then(|item| match item {
            Item::User(said) => Some(said.clone()),
            _ => None,
        });
        (c.session.id.clone().filter(|_| answered), refused)
    });
    chat::with(|c| c.first_prompt = refused);
    chat::launch_with(resume, Launch::default());
}

/// The Sign in button, which spins while the browser sign-in runs.
fn sign_in_button(c: &Chat) -> Node {
    let again: fn() = if c.signin.renewing { renew } else { start };
    row().child(button("Sign in", "default", c.signin.busy, again).prop("size", "sm"))
}

/// An error line of the conversation: with a Sign in button under it when it says nobody is signed in, and it is the last.
pub fn error_line(said: &str, last: bool, c: &Chat) -> Node {
    let line = notice("danger", said);
    if last && needed(said) { stack().prop("gap", "s").child(line).child(sign_in_button(c)) } else { line }
}

/// The banner of a Claude Code that stopped, with Sign in when it stopped for want of one.
pub fn failed_line(why: &str, c: &Chat) -> Node {
    error_line(why, true, c)
}

/// What the sign-in says while it runs, and why it failed.
pub fn status(c: &Chat) -> Option<Node> {
    if c.signin.busy {
        return Some(muted("Signing in. Finish in your browser, and this chat goes on by itself.").key("signin"));
    }
    c.signin.error.as_ref().map(|error| stack().prop("gap", "s").child(notice("danger", format!("Couldn't sign in: {error}"))).child(sign_in_button(c)).key("signin"))
}

const DAY_MS: f64 = 86_400_000.0;
/// How much earlier than it says a login can end, as Claude Code tells it.
const EARLIER: f64 = 3.0 * DAY_MS;
/// Claude Code warns from a week before that.
const WARNED: f64 = EARLIER + 7.0 * DAY_MS;

/// What is said of a login that ends at `ends` at the latest, with how close that is (0 to 2): nothing until it is.
fn ending(ends: f64, now: f64) -> Option<(u8, String)> {
    let day = |ms: f64| {
        let local = local_time::local(ms as i64);
        format!("{} {}", MONTHS[(local.month - 1) as usize], local.day)
    };
    match ends - now {
        left if left >= WARNED => None,
        left if left > EARLIER => Some((0, format!("Your Claude login ends between {} and {}.", day(ends - EARLIER), day(ends)))),
        left if left > 0.0 => Some((1, format!("Your Claude login can end any time until {}.", day(ends)))),
        _ => Some((2, format!("Your Claude login may have ended on {}.", day(ends)))),
    }
}

/// Above the message box while the login is about to end: when, Sign in, and Not now, which puts it away until it is closer.
pub fn ending_line(c: &Chat) -> Option<Node> {
    let ends = c.session.login_ends.filter(|ends| c.signin.renewed != Some(*ends) && !c.signin.busy)?;
    let (close, said) = ending(ends, host::now())?;
    let key = format!("{}:{close}", iso_of(ends));
    (c.login_hidden != key).then(|| {
        row()
            .prop("gap", "s")
            .prop("align", "center")
            .prop("wrap", true)
            .child(text(said).prop("tone", if close == 0 { "muted" } else { "warn" }).prop("size", "small"))
            .child(button("Sign in", "ghost", false, renew).prop("size", "sm").prop("title", "Opens your browser. Claude goes on meanwhile."))
            .child(button("Not now", "ghost", false, move || hide(&key)).prop("size", "sm"))
            .key("login-ends")
    })
}

fn hide(key: &str) {
    chat::with(|c| c.login_hidden = key.to_owned());
    drop(crate::prefs::login_hidden().set(key.to_owned()));
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::{Value, json};
    use wings_plugin::host;

    use super::*;
    use crate::chat::{State, with};

    type Calls = Rc<RefCell<Vec<(String, Value)>>>;

    /// Wings with a sign-in that ends with `code`, and each call it was asked.
    fn wings(code: i64) -> Calls {
        let calls = Calls::default();
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            if let Some(answer) = crate::link::testing::answer(method, params) {
                return Ok(answer);
            }
            Ok(match method {
                "exec" => json!({ "code": code, "stdout": "", "stderr": if code == 0 { "" } else { "Login timed out\n" } }),
                _ => Value::Null,
            })
        });
        calls
    }

    fn asked(calls: &Calls, method: &str) -> Vec<Value> {
        calls.borrow().iter().filter(|(called, _)| called == method).map(|(_, params)| params.clone()).collect()
    }

    /// The sign-ins asked for, and the starts of Claude Code by the Claude Code plugin.
    fn logins(calls: &Calls) -> Vec<Value> {
        asked(calls, "exec").into_iter().filter(|params| params["program"] == "claude" && params["args"][0] == "auth").collect()
    }

    fn starts(calls: &Calls) -> Vec<Value> {
        crate::link::testing::spawned(&calls.borrow())
    }

    /// A chat for the account `work` that Claude Code refused the message "hi" in, for want of a sign-in.
    fn refused() {
        let process = host::spawn("claude", &[], "/work/shop", "", |_| {});
        with(|c| {
            c.cwd = "/work/shop".into();
            c.picked = Some(Some("work".into()));
            c.state = State::Running;
            c.input = Some(process.input().into());
            c.session.items = vec![Item::User("hi".into()), Item::Error("Not logged in · Please run /login".into())];
        });
    }

    #[test]
    fn typing_login_signs_the_chats_account_in_and_is_not_sent_to_claude_code() {
        let calls = wings(0);
        refused();
        with(|c| c.draft = "/login".into());
        chat::send();
        wings_plugin::task::block_on(async {});
        let ran = logins(&calls);
        assert_eq!((ran.len(), ran[0]["program"].clone(), ran[0]["args"].clone()), (1, json!("claude"), json!(["auth", "login"])), "{ran:?}");
        assert_eq!(ran[0]["account"]["pick"]["name"], "work");
        assert_eq!(ran[0]["cwd"], "/work/shop");
        assert!(asked(&calls, "processWrite").is_empty(), "Claude Code would answer that /login isn't available here");
        assert!(with(|c| c.draft.is_empty()));
    }

    /// The sign-in asks Wings for the page Claude Code opens, which opens beside the chat under the chat's account, where
    /// claude.ai is signed in as it: in the system browser it was signed in as whoever was there.
    #[test]
    fn the_sign_in_page_opens_beside_the_chat_under_its_account() {
        let calls = wings(0);
        refused();
        start();
        wings_plugin::task::block_on(async {});
        assert_eq!(logins(&calls)[0]["links"], true);
        let page = "https://claude.com/cai/oauth/authorize?code=true&redirect_uri=http%3A%2F%2Flocalhost%3A63714%2Fcallback&state=xyz";
        crate::artifact::open_authorize(page, with(|c| chat::link_account(c)));
        wings_plugin::task::block_on(async {});
        let opened = asked(&calls, "openView");
        assert_eq!((opened.len(), opened[0]["id"].clone(), opened[0]["args"].clone()), (1, json!("artifact"), json!({ "url": page, "account": { "name": "work" } })), "{opened:?}");
        // Any other link goes where Claude Code would have sent it.
        crate::artifact::open_authorize("https://example.com/", json!(null));
        assert_eq!(asked(&calls, "openUrl"), [json!({ "url": "https://example.com/" })]);
    }

    #[test]
    fn after_signing_in_claude_code_starts_again_and_gets_the_message_it_refused() {
        let calls = wings(0);
        refused();
        start();
        wings_plugin::task::block_on(async {});
        let started = starts(&calls);
        assert_eq!(started.len(), 1, "{started:?}");
        let args = started[0]["args"].to_string();
        assert!(!args.contains("--resume"), "a refused first message left no session to resume: {args}");
        let first: Value = serde_json::from_str(started[0]["input"].as_str().unwrap().lines().find(|line| line.contains("\"user\"")).unwrap()).unwrap();
        assert_eq!(first["message"]["content"], "hi");
        assert!(with(|c| !c.signin.busy && c.signin.error.is_none()));
    }

    /// A chat whose turn ended with the login ending at `ends`, on the last of Nov 2026.
    fn ends_at(ends: &str) {
        host::testing::set_now(wings_plugin::format::parse_time("2026-11-30T12:00:00Z").unwrap());
        with(|c| {
            c.signin = SignIn::default();
            c.login_hidden = String::new();
            c.session.hear(&json!({ "type": "result", "subtype": "success", "result": "", "credential_expires_at": ends }));
        });
    }

    fn line() -> Option<String> {
        with(|c| ending_line(c).map(|node| wings_plugin::ui::export(vec![node]).0.to_string()))
    }

    #[test]
    fn a_login_about_to_end_says_when_as_claude_code_does_from_ten_days_before() {
        ends_at("2026-12-20T17:36:23.870Z");
        assert_eq!(line(), None);
        ends_at("2026-12-06T17:36:23.870Z");
        assert!(line().unwrap().contains("Your Claude login ends between Dec 3 and Dec 6."), "{:?}", line());
        ends_at("2026-12-02T17:36:23.870Z");
        assert!(line().unwrap().contains("can end any time until Dec 2."));
        ends_at("2026-11-29T17:36:23.870Z");
        assert!(line().unwrap().contains("may have ended on Nov 29."));
        // A result that doesn't know keeps what the last one said.
        with(|c| c.session.hear(&json!({ "type": "result", "subtype": "success", "result": "" })));
        assert!(line().is_some());
        with(|c| c.session.login_ends = None);
        assert_eq!(line(), None, "no login to end, as with an API key");
    }

    #[test]
    fn not_now_puts_it_away_until_it_is_closer_and_signing_in_leaves_claude_code_running() {
        let calls = wings(0);
        refused();
        ends_at("2026-12-06T17:36:23.870Z");
        let key = format!("{}:0", iso_of(with(|c| c.session.login_ends).unwrap()));
        hide(&key);
        assert_eq!(line(), None);
        assert_eq!(with(|c| c.login_hidden.clone()), key);
        host::testing::set_now(wings_plugin::format::parse_time("2026-12-04T12:00:00Z").unwrap());
        assert!(line().is_some(), "closer, it shows again");
        renew();
        assert!(with(|c| c.signin.busy) && line().is_none());
        wings_plugin::task::block_on(async {});
        assert_eq!((logins(&calls).len(), starts(&calls).len()), (1, 0), "Claude Code isn't started again");
        // The Claude Code that runs still says the old end; a new one is a new login's.
        with(|c| c.session.hear(&json!({ "type": "result", "subtype": "success", "result": "", "credential_expires_at": "2026-12-06T17:36:23.870Z" })));
        assert_eq!(line(), None);
    }

    #[test]
    fn a_sign_in_that_fails_says_why_offers_it_again_and_leaves_the_chat_as_it_was() {
        let calls = wings(1);
        refused();
        start();
        wings_plugin::task::block_on(async {});
        assert!(starts(&calls).is_empty());
        assert_eq!(with(|c| c.signin.error.clone()).as_deref(), Some("Login timed out"));
        let shown = with(|c| wings_plugin::ui::export(vec![status(c).unwrap()]).0.to_string());
        assert!(shown.contains("Couldn't sign in: Login timed out") && shown.contains("Sign in"), "{shown}");
    }

    #[test]
    fn the_not_logged_in_line_has_a_sign_in_button_that_signs_in_and_other_errors_have_none() {
        let calls = wings(0);
        refused();
        let (tree, handlers) = with(|c| wings_plugin::ui::export(vec![error_line("Not logged in · Please run /login", true, c)]));
        let button = tree[0]["children"][1]["children"][0].clone();
        assert_eq!(button["type"], "Button");
        assert!(handlers.call(button["props"]["onClick"].as_str().unwrap(), &json!({})));
        wings_plugin::task::block_on(async {});
        assert_eq!(logins(&calls).len(), 1);
        let plain = with(|c| wings_plugin::ui::export(vec![error_line("Overloaded", true, c)]).0.to_string());
        assert!(!plain.contains("Sign in"), "{plain}");
        let old = with(|c| wings_plugin::ui::export(vec![error_line("Not logged in · Please run /login", false, c)]).0.to_string());
        assert!(!old.contains("Sign in"), "an earlier error has no button: {old}");
    }
}

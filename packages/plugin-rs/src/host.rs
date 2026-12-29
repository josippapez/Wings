//! What the page reaches of Wings: calls the host answers later, broadcasts between the plugin's frames, focus, the
//! clock and timers.

use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    future::Future,
    pin::Pin,
    rc::Rc,
    task::{Context, Poll, Waker},
};

mod more;
pub use more::*;
mod session;
pub use session::*;

#[cfg(target_arch = "wasm32")]
pub(crate) mod ffi {
    #[link(wasm_import_module = "wings")]
    unsafe extern "C" {
        pub fn render(at: *const u8, len: usize);
        pub fn call(id: u32, method: *const u8, method_len: usize, params: *const u8, params_len: usize);
        pub fn storage(op: *const u8, op_len: usize, key: *const u8, key_len: usize, json: *const u8, json_len: usize) -> u64;
        pub fn broadcast(at: *const u8, len: usize);
        pub fn timer(id: u32, ms: u32);
        pub fn now() -> f64;
        pub fn utc_offset(ms: f64) -> i32;
        pub fn focused() -> i32;
        pub fn view_args() -> u64;
    }
}

/// Outside Wings there is no host: a plugin's own tests, built for this computer, run what doesn't reach for one.
/// Nothing is drawn, a broadcast is kept for `testing::take_broadcasts`, a call is never answered, a timer waits for `testing::fire_timers`, the clock stands at 0 (`testing::set_now` moves it) and the timezone is UTC.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::missing_safety_doc)]
pub(crate) mod ffi {
    pub unsafe fn render(_: *const u8, _: usize) {}
    pub unsafe fn call(_: u32, _: *const u8, _: usize, _: *const u8, _: usize) {}
    pub unsafe fn broadcast(at: *const u8, len: usize) {
        // SAFETY: the caller's live string, as on the wasm side.
        let text = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(at, len) }).into_owned();
        super::testing::SENT.with(|sent| sent.borrow_mut().push(text));
    }
    pub unsafe fn timer(_: u32, _: u32) {}
    pub unsafe fn now() -> f64 {
        super::testing::NOW.with(std::cell::Cell::get)
    }
    pub unsafe fn utc_offset(_: f64) -> i32 {
        0
    }
    pub unsafe fn focused() -> i32 {
        1
    }
    pub unsafe fn view_args() -> u64 {
        0
    }
}

/// What a wait is for: the answer, once it's here, and who to wake.
struct Wait<T> {
    done: Option<T>,
    waker: Option<Waker>,
}

type Shared<T> = Rc<RefCell<Wait<T>>>;

fn finish<T>(wait: &Shared<T>, value: T) {
    let mut wait = wait.borrow_mut();
    wait.done = Some(value);
    if let Some(waker) = wait.waker.take() {
        waker.wake();
    }
}

/// A wait that ends with a `T`.
pub struct Pending<T>(Shared<T>);

impl<T> Future for Pending<T> {
    type Output = T;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut wait = self.0.borrow_mut();
        match wait.done.take() {
            Some(value) => Poll::Ready(value),
            None => {
                wait.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

thread_local! {
    static CALLS: RefCell<HashMap<u32, Shared<Result<Value, String>>>> = RefCell::new(HashMap::new());
    static TIMERS: RefCell<HashMap<u32, Shared<()>>> = RefCell::new(HashMap::new());
    static NEXT: RefCell<u32> = const { RefCell::new(1) };
    static FOCUSED: RefCell<Option<bool>> = const { RefCell::new(None) };
    static ON_BROADCAST: RefCell<Vec<Rc<dyn Fn(&Value)>>> = const { RefCell::new(Vec::new()) };
    static ON_FOCUS: RefCell<Vec<Rc<dyn Fn(bool)>>> = const { RefCell::new(Vec::new()) };
    static ON_MESSAGE: RefCell<HashMap<&'static str, Vec<Rc<dyn Fn(u32, &Value)>>>> = RefCell::new(HashMap::new());
    /// The panes as last heard, once `watch_panes` listens.
    static PANES: RefCell<Option<Vec<Value>>> = const { RefCell::new(None) };
    static WATCHING_PANES: RefCell<bool> = const { RefCell::new(false) };
    static ON_PANES: RefCell<Vec<Rc<dyn Fn(&[Value])>>> = const { RefCell::new(Vec::new()) };
    /// The badge last sent for each pane, as JSON, so one a pane already shows isn't sent again.
    static SENT_BADGES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    /// The same for each pane's status strip.
    static SENT_STATUSES: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
    static ON_TRANSCRIPT: RefCell<Vec<Rc<dyn Fn(&Value)>>> = const { RefCell::new(Vec::new()) };
    static ON_ACTION: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
    /// Who hears the lines a call sends before its answer, by the call's id.
    static OUTPUTS: RefCell<HashMap<u32, Rc<dyn Fn(&Value)>>> = RefCell::new(HashMap::new());
}

/// A stand-in for Wings in a plugin's own tests, which run on this computer where nothing answers a call.
#[cfg(not(target_arch = "wasm32"))]
pub mod testing {
    use serde_json::Value;
    use std::{cell::RefCell, rc::Rc};

    type Answer = Rc<dyn Fn(&str, &Value) -> Result<Value, String>>;

    thread_local! {
        pub(super) static ANSWER: RefCell<Option<Answer>> = const { RefCell::new(None) };
        pub(super) static NOW: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) };
        pub(super) static SENT: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    /// The broadcasts this frame sent since the last call, as the other frames would have received them.
    pub fn take_broadcasts() -> Vec<Value> {
        SENT.with(|sent| std::mem::take(&mut *sent.borrow_mut())).iter().map(|text| serde_json::from_str(text).unwrap_or(Value::Null)).collect()
    }

    /// Has this frame hear `message` as a broadcast from another frame.
    pub fn deliver_broadcast(message: &Value) {
        super::deliver("broadcast", 0, message.to_string());
    }

    /// Has this frame hear what the host tells it as `kind` for the call `id` (a program's `output`, `sessionFrames`, the
    /// window's `focus`, an answer), with `value`, and runs what that wakes, as `wings_deliver` does.
    pub fn deliver(kind: &str, id: u32, value: &Value) {
        super::deliver(kind, id, value.to_string());
        if kind == "output" { crate::settle_output() } else { crate::settle() }
    }

    /// Ends every `sleep` that is waiting, as if its time had passed.
    pub fn fire_timers() {
        let waiting: Vec<_> = super::TIMERS.with(|timers| timers.borrow_mut().drain().map(|(_, wait)| wait).collect());
        for wait in waiting {
            super::finish(&wait, ());
        }
    }

    /// A frame that is both sides: runs what can run, and hears each broadcast it sent as if another frame had, until
    /// nothing is left to do. A page asks main, main answers, and the answer comes back, all on this thread.
    pub fn settle() {
        loop {
            crate::task::run_ready();
            let sent = take_broadcasts();
            if sent.is_empty() {
                return;
            }
            sent.iter().for_each(deliver_broadcast);
        }
    }

    /// From now on, on this thread, the clock stands at `ms`.
    pub fn set_now(ms: f64) {
        NOW.with(|now| now.set(ms));
    }

    /// From now on, on this thread, every `call` is answered at once with what `answer` gives for its method and
    /// params.
    pub fn answer(answer: impl Fn(&str, &Value) -> Result<Value, String> + 'static) {
        ANSWER.with(|slot| *slot.borrow_mut() = Some(Rc::new(answer)));
    }
}

type Action = Rc<dyn Fn(Value) -> Pin<Box<dyn Future<Output = Result<(), String>>>>>;

fn next_id() -> u32 {
    NEXT.with(|next| {
        let id = *next.borrow();
        *next.borrow_mut() = id.wrapping_add(1).max(1);
        id
    })
}

/// A call of `wings.<method>` with the params the JS frame's wrapper would send. It goes out now, so calls made one
/// after another and then awaited run side by side.
pub fn call(method: &str, params: Value) -> Pending<Result<Value, String>> {
    call_as(next_id(), method, params)
}

fn call_as(id: u32, method: &str, params: Value) -> Pending<Result<Value, String>> {
    let wait = Rc::new(RefCell::new(Wait { done: None, waker: None }));
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(answer) = testing::ANSWER.with(|slot| slot.borrow().clone()) {
        wait.borrow_mut().done = Some(answer(method, &params));
        return Pending(wait);
    }
    CALLS.with(|calls| calls.borrow_mut().insert(id, wait.clone()));
    let params = params.to_string();
    // SAFETY: both are live strings, which the host copies before this returns.
    unsafe { ffi::call(id, method.as_ptr(), method.len(), params.as_ptr(), params.len()) };
    Pending(wait)
}

/// Resolves after `ms`.
pub fn sleep(ms: u32) -> Pending<()> {
    let id = next_id();
    let wait = Rc::new(RefCell::new(Wait { done: None, waker: None }));
    TIMERS.with(|timers| timers.borrow_mut().insert(id, wait.clone()));
    // SAFETY: takes two numbers.
    unsafe { ffi::timer(id, ms) };
    Pending(wait)
}

pub(crate) fn fired(id: u32) {
    if let Some(wait) = TIMERS.with(|timers| timers.borrow_mut().remove(&id)) {
        finish(&wait, ());
    }
}

/// What the host tells the frame: an answer to a call, a broadcast, the window's focus, or one of the rest of what a
/// JS frame hears (panes, a tool call, an action, projects, git), which goes to who asked for it with `on`.
pub(crate) fn deliver(kind: &str, id: u32, text: String) {
    match kind {
        "resolve" | "reject" => {
            OUTPUTS.with(|outputs| outputs.borrow_mut().remove(&id));
            let Some(wait) = CALLS.with(|calls| calls.borrow_mut().remove(&id)) else {
                return;
            };
            finish(
                &wait,
                if kind == "resolve" { Ok(serde_json::from_str(&text).unwrap_or(Value::Null)) } else { Err(text) },
            );
        }
        "output" => {
            if let Some(listener) = OUTPUTS.with(|outputs| outputs.borrow().get(&id).cloned()) {
                // A line a program printed isn't JSON: it comes as the text it is.
                listener(&serde_json::from_str(&text).unwrap_or(Value::String(text)));
            }
        }
        "broadcast" => {
            let message = serde_json::from_str(&text).unwrap_or(Value::Null);
            for listener in ON_BROADCAST.with(|list| list.borrow().clone()) {
                listener(&message);
            }
        }
        "focus" => {
            let value = serde_json::from_str::<Value>(&text).is_ok_and(|v| v["focused"] == true);
            if FOCUSED.with(|focused| focused.borrow_mut().replace(value)) == Some(value) {
                return;
            }
            for listener in ON_FOCUS.with(|list| list.borrow().clone()) {
                listener(value);
            }
        }
        _ => {
            let Some(listeners) = ON_MESSAGE.with(|map| map.borrow().get(kind).cloned()) else {
                return;
            };
            let data = serde_json::from_str(&text).unwrap_or(Value::Null);
            for listener in listeners {
                listener(id, &data);
            }
        }
    }
}

/// Hears each message of `kind` the host sends this frame, as the host names it (`panes`, `tool`, `action`,
/// `projects`, `git`, ...), with the id it came with and its JSON. A `tool` is answered by calling `toolDone` with
/// that id as `token`, an `action` by `actionDone`.
pub fn on(kind: &'static str, listener: impl Fn(u32, &Value) + 'static) {
    ON_MESSAGE.with(|map| map.borrow_mut().entry(kind).or_default().push(Rc::new(listener)));
}

/// Keeps the pane list as the host sends it, and forgets the badge of a pane that closed, as the host does.
fn watch_panes() {
    if WATCHING_PANES.with(|watching| watching.replace(true)) {
        return;
    }
    on("panes", |_, list| {
        let list = list.as_array().cloned().unwrap_or_default();
        for sent in [&SENT_BADGES, &SENT_STATUSES] {
            sent.with(|sent| sent.borrow_mut().retain(|pane, _| list.iter().any(|open| open["paneId"] == pane.as_str())));
        }
        PANES.with(|panes| *panes.borrow_mut() = Some(list.clone()));
        for listener in ON_PANES.with(|listeners| listeners.borrow().clone()) {
            listener(&list);
        }
    });
}

/// `wings.onPanes`: every terminal pane, on every change, each with its `paneId`, `cwd`, `command` and project. Ask
/// for it when the frame starts: the first list comes right after.
pub fn on_panes(listener: impl Fn(&[Value]) + 'static) {
    watch_panes();
    let listener: Rc<dyn Fn(&[Value])> = Rc::new(listener);
    ON_PANES.with(|listeners| listeners.borrow_mut().push(listener.clone()));
    // Once more for a listener that comes after the first list.
    if let Some(list) = PANES.with(|panes| panes.borrow().clone()) {
        crate::task::spawn(async move { listener(&list) });
    }
}

/// `wings.onAgents`: the agents that tabs' pages run (a chat's Claude Code, Antigravity ...), in every project, now and on
/// every change, each `{ tab, project, projectId, name, state, summary, asking, mark, sessionId }` with `tab` the id
/// `send_to_agent` takes (`tab-4`) and `state` `working`, `blocked`, `done` or `idle`. The terminals' agents are in `onPanes`.
/// A listener that finds nothing it shows has changed may call `ui::unchanged()`, which spares the page a build for it.
/// Needs the `panes` permission and Wings 0.2.212.
pub fn on_agents(listener: impl Fn(&[Value]) + 'static) {
    on("agents", move |_, list| listener(list.as_array().map(Vec::as_slice).unwrap_or_default()));
}

/// The terminal tabs lent to this tab's page, each `{ paneId, title, running, lent: true, tab, agent }`, now and on every
/// change, for a page whose plugin declares `terminals` in `contributes.ui`: those its agent opened with Wings' `open_pane`
/// (`agent: true`) and those docked in it (`show_project_tab` from the Chat view). A `Terminal` node with a `pane` from it
/// draws that terminal live, bare; `close_project_tab` with its `tab` ends it, and `undock_project_tab` gives a docked one
/// back. Needs Wings 0.2.40; `lent` a Wings after 0.2.197; `agent`, and the agent's terminals as lent tabs, a Wings after
/// 0.2.200 (before, they came first, without `lent`, in a card of Wings').
pub fn on_terminals(listener: impl Fn(&[Value]) + 'static) {
    on("terminals", move |_, list| listener(list.as_array().map(Vec::as_slice).unwrap_or_default()));
}

/// The tabs this tab's page opened for its agent (`open_view_for`), each `{ tab, plugin, view, title, icon, own }` with `tab` the
/// tab's id as a string and `own` true for one moved into a tab of its own (`show_tab`, `move_to_own_tab`), which a page points
/// at rather than draws (`own` needs Wings 0.2.197), now and on every change, for a page whose plugin declares `tabs` in `contributes.ui`. An
/// `ui::tab_view` with a `tab` from it draws that tab's own page where the node is. Needs a Wings with `tabs`.
pub fn on_tabs(listener: impl Fn(&[Value]) + 'static) {
    on("tabs", move |_, list| listener(list.as_array().map(Vec::as_slice).unwrap_or_default()));
}

/// Where this page is drawn, when a plugin's view was opened for another tab (`open_view_for`): `"pane"` when the tab that
/// opened it draws it in its own page, `"page"` when it is shown as a tab of its own. Heard when the page first applies and
/// again only when that changes; a page that wasn't opened for a tab hears nothing. As a page of its own it also hears the tab
/// it was opened for, while that is open, as `{ title, state }` (`state` its agent's `"working"`, `"blocked"`, `"done"`,
/// `"idle"` or null), again as that changes; else null. Needs a Wings after 0.2.183, and 0.2.197 for the opener.
pub fn on_placed(listener: impl Fn(&str, &Value) + 'static) {
    on("placed", move |_, value| listener(value.get("placed").and_then(Value::as_str).unwrap_or_default(), value.get("opener").unwrap_or(&Value::Null)));
}

/// The args this page, open already, was opened with again. Only Wings' Browser hears them: another plugin that opens it
/// (`open_plugin_tab`) gets the one that is open, which opens what the args name. `view_args` stays what the page was first
/// opened with. Needs Wings 0.2.253.
pub fn on_view_args(listener: impl Fn(&Value) + 'static) {
    on("viewArgs", move |_, args| listener(args));
}

/// `wings.setLinkWords`: the link `id` of the plugin's `contributes.links` finds only `words` from now on, like the issue
/// keys there are, or with `None` whatever its pattern matches. Needs Wings 0.2.40.
pub async fn set_link_words(id: &str, words: Option<&[String]>) -> Result<(), String> {
    call("setLinkWords", json!({ "id": id, "words": words })).await.map(drop)
}

type Sent = std::thread::LocalKey<RefCell<HashMap<String, String>>>;

/// Sends `value` for the pane only when it differs from the last one sent, which `sent` keeps. One the host refuses
/// is forgotten, so the next call sends it again.
async fn send_changed(sent: &'static Sent, method: &str, pane: &str, name: &str, value: &Value) -> Result<(), String> {
    watch_panes();
    let now = value.to_string();
    if sent.with(|sent| sent.borrow_mut().insert(pane.to_owned(), now.clone())).as_ref() == Some(&now) {
        return Ok(());
    }
    let answer = call(method, json!({ "paneId": pane, name: value })).await;
    if answer.is_err() {
        sent.with(|sent| {
            let mut sent = sent.borrow_mut();
            if sent.get(pane) == Some(&now) {
                sent.remove(pane);
            }
        });
    }
    answer.map(drop)
}

/// `wings.setBadge`: the badge the pane `pane` shows for this plugin, or none for null. One the pane already shows
/// isn't sent again, so a plugin can set every pane's badge on every look.
pub async fn set_badge(pane: &str, badge: &Value) -> Result<(), String> {
    send_changed(&SENT_BADGES, "setBadge", pane, "badge", badge).await
}

/// `wings.setPaneStatus`: the strip under the pane's terminal, with up to 4 figures and the lines of the card shown
/// when you point at it, or none for null. One the pane already shows isn't sent again.
pub async fn set_pane_status(pane: &str, status: &Value) -> Result<(), String> {
    send_changed(&SENT_STATUSES, "setPaneStatus", pane, "status", status).await
}

/// `wings.notify`: a notification with this title and body.
pub fn notify(title: &str, body: &str) -> Pending<Result<Value, String>> {
    call("notify", json!({ "title": title, "body": body }))
}

/// `wings.notify` from a page shown as a tab, which a click on the system's notification comes back to: Wings comes forward, in
/// the tab's project, with that tab shown. From anywhere else it is `notify`.
pub fn notify_tab(title: &str, body: &str) -> Pending<Result<Value, String>> {
    call("notify", json!({ "title": title, "body": body, "tab": true }))
}

/// `wings.statusline`: what Claude Code last told `wings statusline`: each account's limits, and each session's
/// context.
pub fn statusline() -> Pending<Result<Value, String>> {
    call("statusline", json!({}))
}

/// `wings.reportUsage` (Wings 0.2.69): the limits of a Claude Code account (`None` the default one) as Claude Code told the
/// plugin, each window `(percent used, resets at in epoch seconds)`. Wings keeps them with the status line's and doesn't
/// ask Anthropic for that account for a minute. Needs `permissions.statusline`.
pub fn report_usage(account: Option<&str>, five_hour: Option<(f64, Option<f64>)>, seven_day: Option<(f64, Option<f64>)>) -> Pending<Result<Value, String>> {
    let window = |window: Option<(f64, Option<f64>)>| window.map(|(used, resets)| json!({ "usedPercentage": used, "resetsAt": resets }));
    call("reportUsage", json!({ "account": account, "fiveHour": window(five_hour), "sevenDay": window(seven_day) }))
}

/// `wings.exec`: runs a program the manifest allows and answers `{ code, stdout, stderr }`.
pub fn exec(program: &str, args: &[&str]) -> Pending<Result<Value, String>> {
    call("exec", json!({ "program": program, "args": args, "cwd": null, "timeoutMs": null, "stream": false }))
}

/// `wings.exec` in the folder `cwd`.
pub fn exec_in(cwd: &str, program: &str, args: &[&str]) -> Pending<Result<Value, String>> {
    call("exec", json!({ "program": program, "args": args, "cwd": cwd, "timeoutMs": null, "stream": false }))
}

/// `wings.exec` that Wings stops after `timeout_ms`, for a program that waits on you, like a sign-in in a browser.
pub fn exec_timeout(program: &str, args: &[&str], timeout_ms: u32) -> Pending<Result<Value, String>> {
    call("exec", json!({ "program": program, "args": args, "cwd": null, "timeoutMs": timeout_ms, "stream": false }))
}

/// `wings.exec` in the folder `cwd`, under a Claude Code account, that Wings stops after `timeout_ms` when it is given.
/// Without a session of its own the account is the project's that holds `cwd`. Needs Wings 0.2.39.
pub fn exec_as(account: &Account, cwd: &str, program: &str, args: &[&str], timeout_ms: Option<u32>) -> Pending<Result<Value, String>> {
    call("exec", json!({ "program": program, "args": args, "cwd": cwd, "timeoutMs": timeout_ms, "stream": false, "account": account.0 }))
}

/// `exec_as` that hands `on_link` each link the program opens in a browser, which then doesn't open: Claude Code's sign-in
/// page, say, for the plugin to show signed in as the account it signs in. An older Wings opens them in the system browser.
/// Needs Wings 0.2.170.
pub fn exec_as_opening(account: &Account, cwd: &str, program: &str, args: &[&str], timeout_ms: Option<u32>, on_link: impl Fn(&str) + 'static) -> Pending<Result<Value, String>> {
    let id = next_id();
    OUTPUTS.with(|outputs| {
        outputs.borrow_mut().insert(
            id,
            Rc::new(move |sent: &Value| {
                if let Some(link) = sent["link"].as_str() {
                    on_link(link);
                }
            }),
        )
    });
    call_as(id, "exec", json!({ "program": program, "args": args, "cwd": cwd, "timeoutMs": timeout_ms, "stream": false, "links": true, "account": account.0 }))
}

/// `wings.projects`: every project, each with its `id`, `path` and `name`.
pub fn projects() -> Pending<Result<Value, String>> {
    call("projects", json!({}))
}

/// `wings.onProjects`: the projects, on every change. Ask for it when the frame starts: the first list comes right
/// after.
pub fn on_projects(listener: impl Fn(&[Value]) + 'static) {
    on("projects", move |_, list| listener(list.as_array().map_or(&[], Vec::as_slice)));
}

/// `wings.openPane`: a new terminal tab in the folder `cwd`, which has to be in one of your projects.
pub fn open_pane(cwd: &str) -> Pending<Result<Value, String>> {
    call("openPane", json!({ "command": null, "args": [], "cwd": cwd, "placement": "tab" }))
}

/// `wings.pastSessions`: the Claude Code sessions of the project on screen, most recent first, that match `query`, at
/// most `limit`: each `{ id, title, firstPrompt, cwd, gitBranch, lastActiveMs, messages }`. Needs `user` in
/// `permissions.transcript`.
pub fn past_sessions(query: &str, limit: u32) -> Pending<Result<Value, String>> {
    call("pastSessions", json!({ "query": query, "limit": limit }))
}

/// `wings.pastSessions` for the project `project_id` (an `id` of `projects`) instead of the one on screen. Needs
/// Wings 0.2.36.
pub fn past_sessions_in(project_id: &str, query: &str, limit: u32) -> Pending<Result<Value, String>> {
    call("pastSessions", json!({ "projectId": project_id, "query": query, "limit": limit }))
}

/// `wings.openHistory`: Wings' Past sessions sheet over the project on screen, whose Resume continues a session of an
/// agent the plugin's views resume (a view's `resumes`), of this project, in this tab's page. It answers once the sheet
/// closes: `{ resume, cwd }` with the session you resumed here, or null. Needs a page shown as a tab and Wings 0.2.54.
pub fn open_history_here() -> Pending<Result<Value, String>> {
    call("openHistory", json!({ "resumeIn": "this tab" }))
}

/// `wings.showTab`: brings the tab `tab`, one of the ids `on_tabs` told this page of, to the front, as the tab of its own page rather
/// than drawn in this one (an `ui::tab_view` of it goes). Needs a page shown as a tab whose plugin declares `tabs` in
/// `contributes.ui`; Wings refuses a tab this page's tab didn't open. Needs a Wings with `showTab`.
pub fn show_tab(tab: &str) -> Pending<Result<Value, String>> {
    call("showTab", json!({ "tab": tab }))
}

/// `wings.placeTab`: puts the tab `tab`, one of the ids `on_tabs` told this page of that was moved into a tab of its own, back
/// into this page, which stays in front: `on_tabs` hears it isn't `own` any more. Only right after a click or key in the page,
/// whose plugin declares `tabs` in `contributes.ui`. Needs Wings 0.2.197.
pub fn dock_tab(tab: &str) -> Pending<Result<Value, String>> {
    call("placeTab", json!({ "tab": tab, "to": "beside" }))
}

/// `wings.placeTab`: this page, opened for another tab and drawn in it (`on_placed` "pane"), moves into a tab of its own, which
/// comes to the front. Only right after a click or key in the page. Needs Wings 0.2.197.
pub fn move_to_own_tab() -> Pending<Result<Value, String>> {
    call("placeTab", json!({ "to": "own" }))
}

/// `wings.placeTab`: this page, opened for another tab and shown as a tab of its own, goes back into that tab's page, which
/// comes to the front. Refused once that tab closed. Only right after a click or key in the page. Needs Wings 0.2.197.
pub fn move_beside_opener() -> Pending<Result<Value, String>> {
    call("placeTab", json!({ "to": "beside" }))
}

/// `wings.placeTab`: the tab this page was opened for comes to the front, and this page stays where it is. Refused once that
/// tab closed. Only right after a click or key in the page. Needs Wings 0.2.197.
pub fn show_opener() -> Pending<Result<Value, String>> {
    call("placeTab", json!({ "to": "opener" }))
}

/// `wings.placeTab`: this page, opened for another tab and drawn in it, is put away: that tab's page hears it (`away` in
/// `on_tabs` grows) and stops drawing it, and this page's tab stays. Only right after a click or key in the page. Needs
/// Wings 0.2.253.
pub fn put_away() -> Pending<Result<Value, String>> {
    call("placeTab", json!({ "to": "away" }))
}

/// The tabs of the project that holds this tab's page, in the tab strip's order, now and on every change, for a page whose
/// plugin declares `permissions.projectTabs`. Each is `{ tab, kind, plugin?, view?, title, icon?, state, running, current, docked? }`:
/// `tab` the tab's id as a string, `kind` `"chat"` (a Claude chat), `"terminal"` or `"page"` (another plugin page, with its
/// `plugin`, `view` and `icon`), `state` its agent's `"working"`, `"blocked"`, `"done"` or `"idle"` or null, `running` the
/// programs its terminals run (like `node`), `current` true for this page's own tab, and `docked` true on a terminal docked
/// in this page (a Wings after 0.2.197). Only the project on screen is heard; the list comes again when you come back to it.
/// Needs Wings 0.2.197.
pub fn on_project_tabs(listener: impl Fn(&[Value]) + 'static) {
    on("projectTabs", move |_, list| listener(list.as_array().map(Vec::as_slice).unwrap_or_default()));
}

/// `wings.showProjectTab`: brings the tab `tab`, an id from `on_project_tabs`, to the front. In the Chat view a terminal
/// docks in this page instead, for a plugin that declares `terminals`: the window stays in Chat, the answer is
/// `{"docked":true}`, and `on_terminals` lists it (a Wings after 0.2.197; 0.2.197 switches to the Terminals view). Only
/// right after a click or key in the page, from a page shown as a tab whose plugin declares `permissions.projectTabs`; a
/// tab of another project is refused. Needs Wings 0.2.197.
pub fn show_project_tab(tab: &str) -> Pending<Result<Value, String>> {
    call("showProjectTab", json!({ "tab": tab }))
}

/// `wings.undockProjectTab`: the terminal tab `tab`, docked in this page by `show_project_tab`, leaves it and goes on in its
/// tab. One docked in another page stays there. Only right after a click or key in the page, as `show_project_tab`. Needs
/// a Wings after 0.2.197.
pub fn undock_project_tab(tab: &str) -> Pending<Result<Value, String>> {
    call("undockProjectTab", json!({ "tab": tab }))
}

/// `wings.closeProjectTab`: closes the tab `tab`, an id from `on_project_tabs`, as its close button in Wings' strip does,
/// without asking; a terminal docked in a page is closed with its tab. This page's own tab (`current`) and a tab of another
/// project are refused. Only right after a click or key in the page, as `show_project_tab`. Needs a Wings after 0.2.199.
pub fn close_project_tab(tab: &str) -> Pending<Result<Value, String>> {
    call("closeProjectTab", json!({ "tab": tab }))
}

/// `wings.openPalette`: opens Wings' palette (Cmd-K), with `query` typed in its field when given. Only right after a click
/// or key in the page, whose plugin declares `permissions.projectTabs`. Needs Wings 0.2.197.
pub fn open_palette(query: Option<&str>) -> Pending<Result<Value, String>> {
    call("openPalette", json!({ "query": query }))
}

/// `wings.openPane` running `command` with `args` in the folder `cwd`, in a new terminal tab that takes the place of this
/// page's tab, which closes. Needs a page shown as a tab and Wings 0.2.54.
pub fn open_pane_in_place(command: &str, args: &[&str], cwd: &str) -> Pending<Result<Value, String>> {
    call("openPane", json!({ "command": command, "args": args, "cwd": cwd, "placement": "replace" }))
}

/// `wings.setAgent`: this tab's page runs an agent, which the sidebar's Agents lists with the terminals' agents: its
/// state (`working`, `blocked`, `done` or `idle`), its name and what it does now. `None` takes it off the list. Needs
/// `"agents"` in `contributes.ui` and Wings 0.2.34.
pub fn set_agent(agent: Option<(&str, &str, Option<&str>)>) -> Pending<Result<Value, String>> {
    let agent = agent.map(|(state, name, summary)| json!({ "state": state, "name": name, "summary": summary }));
    call("setAgent", json!({ "agent": agent }))
}

/// What `set_agent_report` tells Wings of the agent a tab's page runs.
pub struct AgentReport<'a> {
    /// `working`, `blocked`, `done` or `idle`.
    pub state: &'a str,
    pub name: &'a str,
    /// What it does now, or what it waits for.
    pub summary: Option<&'a str>,
    /// It shows a prompt (a permission card) that a message could answer, so Wings refuses other agents' messages. A
    /// `blocked` agent without one takes them. An older Wings than 0.2.149 refuses them for every blocked agent.
    pub asking: bool,
    /// The Claude Code session it runs, once it has one.
    pub session: Option<&'a str>,
    /// The Claude Code account it runs under, by name, `Some(None)` being the default one; `None` while unknown.
    pub account: Option<Option<&'a str>>,
    /// The name of the provider mark Wings draws on its card, like `claude` or `antigravity`; the Claude mark when `None`.
    pub mark: Option<&'a str>,
    /// The Claude Code session of the agent that opened this one (`open_chat`'s caller): Wings lists this agent under that
    /// agent's row, in whichever project it runs.
    pub opener: Option<&'a str>,
}

/// `set_agent`, with the session and the account, which other Claude Code sessions see in Wings' `list_sessions` and
/// reach it by with `send_to_agent` (`on_agent_message`). Needs Wings 0.2.54 for those two; an older one lists the agent
/// in the sidebar without them.
pub fn set_agent_report(agent: Option<AgentReport>) -> Pending<Result<Value, String>> {
    let agent = agent.map(|agent| {
        let mut said = json!({ "state": agent.state, "name": agent.name, "summary": agent.summary, "asking": agent.asking, "sessionId": agent.session, "mark": agent.mark });
        if let Some(name) = agent.account {
            said["account"] = json!({ "name": name });
        }
        if let Some(opener) = agent.opener {
            said["opener"] = json!(opener);
        }
        said
    });
    call("setAgent", json!({ "agent": agent }))
}

/// Hears what another agent sends this tab's agent with Wings' `send_to_agent`: the text, and whether to send it now,
/// which only the user's "Let agents message each other" setting gives. Then, and only then, Wings lets the page make one
/// write to its program in the next few seconds, so `listener` sends it right away. `listener` answers whether it sent
/// it, or why it won't take it, which is what the other agent is told. Needs a page that says it runs an agent
/// (`set_agent_report`) and Wings 0.2.54.
pub fn on_agent_message(listener: impl Fn(&str, bool) -> Result<bool, String> + 'static) {
    on("agentMessage", move |token, message| {
        let (text, is_error) = match listener(message["text"].as_str().unwrap_or_default(), message["submit"] == true) {
            Ok(submitted) => (json!({ "submitted": submitted }).to_string(), false),
            Err(why) => (why, true),
        };
        drop(call("toolDone", json!({ "token": token, "text": text, "isError": is_error })));
    });
}

/// `wings.setTabTitle`: names the tab this page shows in, as a terminal's tab shows what runs in it: one line of at most
/// 80 characters, or `None` for its view's title again. Wings 0.2.37. In a sidebar's page it names the sidebar's header
/// in place of the manifest's title, until the page closes (Wings 0.2.96).
pub fn set_tab_title(title: Option<&str>) -> Pending<Result<Value, String>> {
    call("setTabTitle", json!({ "title": title }))
}

/// `wings.closeTab`: closes the tab this page shows in, and no other tab of its view. Wings 0.2.36.
pub fn close_tab() -> Pending<Result<Value, String>> {
    call("closeTab", json!({}))
}

/// `wings.moveTab`: moves the tab this page shows in, with the tabs it opened, into the innermost Wings project that holds
/// `folder`, an absolute path, as a chat whose agent went into a worktree belongs with that worktree's tabs. A tab on screen
/// takes the window with it. Answers with that project's folder. A folder no project holds is refused, and the tab stays
/// where it is. Needs Wings 0.2.242.
pub fn move_tab(folder: &str) -> Pending<Result<Value, String>> {
    call("moveTab", json!({ "folder": folder }))
}

/// `wings.closePane`: ends the program in a pane of the project on screen and closes the pane. Needs `panes`.
pub fn close_pane(pane: &str) -> Pending<Result<Value, String>> {
    call("closePane", json!({ "paneId": pane }))
}

/// `wings.platform`: the system Wings runs on, `macos`, `windows` or `linux`, for words that name a thing of one system
/// where no path says which (`paths` reads it from a path). A Wings without the call is a Mac's.
pub async fn platform() -> String {
    call("platform", json!({})).await.ok().and_then(|answer| answer.as_str().map(str::to_owned)).unwrap_or_else(|| "macos".to_owned())
}

/// `wings.pluginFolder`: the full path of the folder this plugin is installed in, for a program it runs that reads files
/// the plugin ships (Wings 0.2.252). An update may put the plugin's files there anew.
pub async fn plugin_folder() -> Result<String, String> {
    call("pluginFolder", json!({})).await?.as_str().map(str::to_owned).ok_or_else(|| "Wings named no folder".into())
}

/// `wings.disks`: the disks Finder shows, each with its `name`, `mount`, `total` and `free`.
pub fn disks() -> Pending<Result<Value, String>> {
    call("disks", json!({}))
}

/// A search of a disk that is running. Letting go of it doesn't stop the search.
pub struct Search {
    token: String,
    answer: Pending<Result<Value, String>>,
}

impl Search {
    /// What stops this search, to keep where a Stop button reaches it.
    pub fn stopper(&self) -> Stopper {
        Stopper(self.token.clone())
    }
}

impl Future for Search {
    type Output = Result<Value, String>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.answer).poll(cx)
    }
}

#[derive(Clone)]
pub struct Stopper(String);

impl Stopper {
    /// Stops the search, which then fails with "The scan was stopped".
    pub fn stop(&self) {
        drop(call("diskUsageCancel", json!({ "token": self.0 })));
    }
}

/// `wings.diskFind`: the files and folders under `path` called one of `names`, as `{ paths, entries }`, without going
/// into a folder called one of `skip`. `on_progress` hears how far it is, as `{ entries, path }`, while it runs.
pub fn disk_find(path: &str, names: &[&str], skip: &[&str], on_progress: impl Fn(&Value) + 'static) -> Search {
    let id = next_id();
    let token = format!("find-{id}");
    OUTPUTS.with(|outputs| outputs.borrow_mut().insert(id, Rc::new(on_progress)));
    let answer = call_as(id, "diskFind", json!({ "path": path, "names": names, "skip": skip, "token": token, "stream": true }));
    Search { token, answer }
}

/// `wings.transcript`: the entries of a Claude session's transcript of the `kinds` the manifest allows, oldest
/// first; with `last`, only that many of the newest.
pub fn transcript(session: &str, kinds: &[&str], last: Option<u32>) -> Pending<Result<Value, String>> {
    call("transcript", json!({ "sessionId": session, "types": kinds, "last": last }))
}

/// `transcript_with_images` with each string of an entry cut to `cut` characters, a long tool output or a whole file
/// that would be, which lets `last` ask for up to 10,000 entries: a long session's whole history reads in a few MB, about
/// what 400 whole entries take. Needs Wings 0.2.43; an older one reads the newest 1,000 whole.
pub fn transcript_cut(session: &str, kinds: &[&str], last: u32, cut: u32) -> Pending<Result<Value, String>> {
    call("transcript", json!({ "sessionId": session, "types": kinds, "last": last, "images": "register", "cut": cut }))
}

/// `wings.transcript` that keeps the pictures out of the page (Wings 0.2.40). Each image block of an entry, in a message
/// or in a tool result, comes back as `{ "type": "image", "source": { "type": "registered", "id": ... } }`, the id to
/// give `ui::image`, and as `{ "type": "unavailable" }` when Wings won't keep it. A page has 64 MB, and a transcript with
/// screenshots in it is more than that as base64.
pub fn transcript_with_images(session: &str, kinds: &[&str], last: Option<u32>) -> Pending<Result<Value, String>> {
    call("transcript", json!({ "sessionId": session, "types": kinds, "last": last, "images": "register" }))
}

/// `transcript_with_images` of the subagent `agent` (Claude Code's agent id) of the session `session`: its own transcript,
/// which Wings finds in the session's folder. Needs Wings 0.2.41.
pub fn subagent_transcript(session: &str, agent: &str, kinds: &[&str], last: Option<u32>) -> Pending<Result<Value, String>> {
    call("transcript", json!({ "sessionId": session, "agent": agent, "types": kinds, "last": last, "images": "register" }))
}

/// `subagent_transcript` with each string of an entry cut to `cut` characters, as `transcript_cut` does for a session's
/// own: up to 10,000 entries of a long subagent's transcript, each tool output cut. Needs Wings 0.2.43.
pub fn subagent_transcript_cut(session: &str, agent: &str, kinds: &[&str], last: u32, cut: u32) -> Pending<Result<Value, String>> {
    call("transcript", json!({ "sessionId": session, "agent": agent, "types": kinds, "last": last, "images": "register", "cut": cut }))
}

/// `wings.registerImage` (Wings 0.2.40): keeps a picture, a png, jpeg, gif or webp of up to 5 MB as base64, in Wings
/// under `id` (up to 64 letters, digits, `-` and `_`) for `ui::image` nodes to show. Send it once: a node names it by id,
/// so the bytes don't travel with each render. Wings keeps the most recently shown ones, so a node for one it let go of
/// shows a note. Nobody waits for it.
pub fn register_image(id: &str, data: &str) {
    drop(call("registerImage", json!({ "id": id, "data": data })));
}

/// `wings.onTranscript`: each entry Claude Code appends to the transcript of a session in a pane, as
/// `{ sessionId, entry }`.
pub fn on_transcript(listener: impl Fn(&Value) + 'static) {
    let first = ON_TRANSCRIPT.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        listeners.push(Rc::new(listener));
        listeners.len() == 1
    });
    if first {
        on("transcript", |_, entry| {
            for listener in ON_TRANSCRIPT.with(|listeners| listeners.borrow().clone()) {
                listener(entry);
            }
        });
    }
}

/// `wings.onAction`: a button of one of this plugin's badges was clicked. `listener` gets `{ paneId, actionId }`, and
/// the button shows progress until it is done. Its error shows by the button.
pub fn on_action<F, Fut>(listener: F)
where
    F: Fn(Value) -> Fut + 'static,
    Fut: Future<Output = Result<(), String>> + 'static,
{
    let first = ON_ACTION.with(|listeners| {
        let mut listeners = listeners.borrow_mut();
        listeners.push(Rc::new(move |action| Box::pin(listener(action))));
        listeners.len() == 1
    });
    if first {
        on("action", |token, action| {
            let action = action.clone();
            crate::task::spawn(async move {
                let mut error = None;
                for listener in ON_ACTION.with(|listeners| listeners.borrow().clone()) {
                    if let Err(message) = listener(action.clone()).await {
                        error = Some(message);
                    }
                }
                drop(call("actionDone", json!({ "token": token, "error": error })));
            });
        });
    }
}

/// `wings.ports`: the programs in terminal panes that listen on a local port, each with its `paneId`, `name`, `port`
/// and `startedAt`.
pub fn ports() -> Pending<Result<Value, String>> {
    call("ports", json!({}))
}

/// What `read_pane` read of a terminal pane.
#[derive(Clone, Debug, PartialEq)]
pub struct PaneText {
    /// Its last lines as plain text, without colors or cursor moves, and without blank lines at the end.
    pub text: String,
    /// Whether older output was left out.
    pub cut: bool,
}

/// `wings.readPane`: the last `lines` lines (up to 500, and 64 KB) the terminal pane `pane_id` shows, as Wings'
/// `read_pane` tool reads them. Needs `permissions.paneOutput` and Wings 0.2.61: an older Wings refuses it as an
/// unknown method. The call goes out now.
pub fn read_pane(pane_id: &str, lines: u32) -> impl Future<Output = Result<PaneText, String>> + use<> {
    let answer = call("readPane", json!({ "paneId": pane_id, "lines": lines }));
    async move {
        let mut answer = answer.await?;
        let Some(Value::String(text)) = answer.get_mut("text").map(Value::take) else {
            return Err("readPane answered without text".into());
        };
        Ok(PaneText { text, cut: answer["cut"] == true })
    }
}

/// `wings.storage`: what the plugin keeps between runs, shared by its frames. Answered at once.
pub mod storage {
    #[cfg(target_arch = "wasm32")]
    use super::ffi;
    use serde_json::Value;

    /// Outside Wings nothing is kept: every key reads as null.
    #[cfg(not(target_arch = "wasm32"))]
    fn ask(_: &str, _: &str, _: &str) -> Result<Value, String> {
        Ok(Value::Null)
    }

    #[cfg(target_arch = "wasm32")]
    fn ask(op: &str, key: &str, json: &str) -> Result<Value, String> {
        // SAFETY: the three are live strings, which the host copies before this returns.
        let packed = unsafe { ffi::storage(op.as_ptr(), op.len(), key.as_ptr(), key.len(), json.as_ptr(), json.len()) };
        // SAFETY: the host wrote its answer into `wings_alloc` memory and returned where, and how long it is.
        let answer = unsafe { crate::taken((packed >> 32) as usize as *mut u8, (packed & 0xffff_ffff) as usize) };
        let mut answer: Value = serde_json::from_str(&answer).map_err(|error| error.to_string())?;
        match answer.get("error").and_then(Value::as_str) {
            Some(error) => Err(error.to_owned()),
            None => Ok(answer["ok"].take()),
        }
    }

    /// The value kept under `key`, or null.
    pub fn get(key: &str) -> Result<Value, String> {
        ask("get", key, "")
    }

    pub fn set(key: &str, value: &Value) -> Result<(), String> {
        ask("set", key, &value.to_string()).map(drop)
    }

    pub fn delete(key: &str) -> Result<(), String> {
        ask("delete", key, "").map(drop)
    }

    pub fn keys() -> Result<Value, String> {
        ask("keys", "", "")
    }

    /// The `[key, value]` pairs whose key starts with `prefix`.
    pub fn entries(prefix: &str) -> Result<Value, String> {
        ask("entries", prefix, "")
    }
}

/// Sends `message` to the plugin's other frames.
pub fn broadcast(message: &Value) {
    let json = message.to_string();
    // SAFETY: a live string, which the host copies before this returns.
    unsafe { ffi::broadcast(json.as_ptr(), json.len()) };
}

pub fn on_broadcast(listener: impl Fn(&Value) + 'static) {
    ON_BROADCAST.with(|list| list.borrow_mut().push(Rc::new(listener)));
}

/// Whether Wings is in front and this page is shown.
pub fn focused() -> bool {
    // SAFETY: takes nothing.
    FOCUSED.with(|focused| *focused.borrow()).unwrap_or_else(|| unsafe { ffi::focused() } != 0)
}

/// `wings.viewArgs`: what `open_view` opened this page's tab with, or none for a page opened without args. Needs
/// Wings 0.2.21: on an older one a module that calls this doesn't load. A settings page split in
/// `contributes.settings.pages` gets `{ "page": "<id>" }` (Wings 0.2.158), and none on an older Wings.
pub fn view_args() -> Option<Value> {
    // SAFETY: takes nothing.
    let packed = unsafe { ffi::view_args() };
    let len = (packed & 0xffff_ffff) as usize;
    if len == 0 {
        return None;
    }
    // SAFETY: the host wrote the args into `wings_alloc` memory and returned where, and how long they are.
    serde_json::from_str(&unsafe { crate::taken((packed >> 32) as usize as *mut u8, len) }).ok()
}

/// Hears each change of `focused`.
pub fn on_focus(listener: impl Fn(bool) + 'static) {
    ON_FOCUS.with(|list| list.borrow_mut().push(Rc::new(listener)));
}

/// Milliseconds since the epoch.
pub fn now() -> f64 {
    // SAFETY: takes nothing.
    unsafe { ffi::now() }
}

/// How far this Mac's timezone is ahead of UTC at `ms`, in minutes.
pub fn utc_offset(ms: f64) -> i32 {
    // SAFETY: takes a number.
    unsafe { ffi::utc_offset(ms) }
}

/// What `wings.fetch` answers: the status and the body as text.
pub struct Response {
    pub status: u16,
    pub body: String,
}

/// `wings.fetch`, with the plugin's secret `bearer` as the token when given. The body is JSON. `url` is under an entry of
/// `permissions.fetch`: https, or http to a server on this computer on one port like `http://127.0.0.1:4096/`, written
/// with the entry's host and port and sent no `bearer` (Wings 0.2.59). Redirects aren't followed.
pub async fn fetch(url: &str, method: &str, body: Option<&Value>, bearer: Option<&str>) -> Result<Response, String> {
    let mut params = json!({ "url": url, "method": method, "headers": {} });
    if let Some(body) = body {
        params["headers"] = json!({ "Content-Type": "application/json" });
        params["body"] = body.to_string().into();
    }
    if let Some(bearer) = bearer {
        params["bearer"] = bearer.into();
    }
    let answer = call("fetch", params).await?;
    Ok(Response {
        status: answer["status"].as_u64().unwrap_or(0) as u16,
        body: answer["body"].as_str().unwrap_or_default().to_owned(),
    })
}

pub async fn secret_has(name: &str) -> Result<bool, String> {
    Ok(call("secretHas", json!({ "name": name })).await? == true)
}

pub async fn secret_set(name: &str, value: &str) -> Result<(), String> {
    call("secretSet", json!({ "name": name, "value": value })).await.map(drop)
}

pub async fn secret_delete(name: &str) -> Result<(), String> {
    call("secretDelete", json!({ "name": name })).await.map(drop)
}

thread_local! {
    static SENT_LABELS: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// `wings.setSidebarLabel`: the text by the title bar button of the plugin's sidebar or view `sidebar`, or none, and
/// the `(label, value)` rows shown when you point at it. A label that is the one last sent isn't sent again.
pub fn set_sidebar_label(sidebar: &str, label: Option<&str>, rows: &[(&str, &str)]) {
    let rows: Vec<Value> = rows.iter().map(|(label, value)| json!({ "label": label, "value": value })).collect();
    let sent = json!([label, rows]).to_string();
    if SENT_LABELS.with(|labels| labels.borrow_mut().insert(sidebar.to_owned(), sent.clone())).as_ref() == Some(&sent) {
        return;
    }
    let answer = call("setSidebarLabel", json!({ "sidebarId": sidebar, "label": label, "rows": rows }));
    let sidebar = sidebar.to_owned();
    crate::task::spawn(async move {
        // Refused: not shown, so the same label is sent again next time.
        if answer.await.is_err() {
            SENT_LABELS.with(|labels| {
                let mut labels = labels.borrow_mut();
                if labels.get(&sidebar) == Some(&sent) {
                    labels.remove(&sidebar);
                }
            });
        }
    });
}

thread_local! {
    static SENT_DOCK: RefCell<HashMap<String, String>> = RefCell::new(HashMap::new());
}

/// `wings.setDockStatus`: what the plugin's icon in the sidebar's plugin line shows, or nothing for `null`. A `status`
/// is `{ value, tone, detail, rows, actions }`: a short `value` beside its name in the Plugins list, a `tone` (`info`,
/// `success`, `warning` or `danger`; none is quiet) for the dot on its icon, and the card shown when you point at the
/// icon: a `detail` line, up to 3 `rows` of `{ label, value, tone }` and up to 2 `actions` of `{ id, label, primary }`.
/// `working: true` says something runs right now: the icon shows the agents' working spinner in place of its tone dot
/// (and the Plugins list too), and the card one beside its name. A row takes `working: true` for a working dot and
/// `since`, epoch milliseconds (`now()`) of when the thing started, which the card counts up beside the value ("12s",
/// "3m 4s") without the plugin sending anything again. Set them only while it is true. Drawn by Wings 0.2.184 and
/// later; an older Wings ignores both, and shows the status as it did.
/// A click on an action reaches `on_action` as `{ source: "dock", projectId, actionId }`. With a `project` it is that
/// project's status, shown while the project is, and without one it is the plugin's own for every project. A status
/// that is the one last sent for the same project isn't sent again.
pub fn set_dock_status(project: Option<&str>, status: &Value) {
    let key = project.unwrap_or_default().to_owned();
    let sent = status.to_string();
    if SENT_DOCK.with(|dock| dock.borrow_mut().insert(key.clone(), sent.clone())).as_ref() == Some(&sent) {
        return;
    }
    let answer = call("setDockStatus", json!({ "projectId": project, "status": status }));
    crate::task::spawn(async move {
        // Refused, by an older Wings too: not shown, so the same status is sent again next time.
        if answer.await.is_err() {
            SENT_DOCK.with(|dock| {
                let mut dock = dock.borrow_mut();
                if dock.get(&key) == Some(&sent) {
                    dock.remove(&key);
                }
            });
        }
    });
}

/// `wings.openView`: shows the plugin's sidebar or view `id`. Nobody waits for it.
pub fn open_view(id: &str) {
    drop(call("openView", json!({ "id": id, "newTab": false })));
}

/// `wings.openView` with `as` ("tab", ...) and the `args` the view reads with `view_args`. A tab that is open with equal
/// args is shown rather than opened again.
pub fn open_view_with(id: &str, place: &str, args: &Value) -> Pending<Result<Value, String>> {
    call("openView", json!({ "id": id, "as": place, "args": args, "newTab": false }))
}

/// `open_view_with` in a window of its own, `size` points wide and high when given: the app keeps it on the screen and no
/// smaller than 320 by 240, and answers `{ width, height }` it got (null without a size). The view has to list `window` in
/// `opens`, and a view with `multiple` gets a new window each time. Needs Wings 0.2.114.
pub fn open_window(id: &str, args: &Value, size: Option<(f64, f64)>) -> Pending<Result<Value, String>> {
    let mut params = json!({ "id": id, "as": "window", "args": args, "newTab": false });
    if let Some((width, height)) = size {
        params["width"] = json!(width);
        params["height"] = json!(height);
    }
    call("openView", params)
}

/// `open_view_with` as a tab, which, when it is a new one, goes right after the tab of this page in the tab bar rather than
/// at its end. Needs Wings 0.2.41.
pub fn open_tab_beside(id: &str, args: &Value) -> Pending<Result<Value, String>> {
    call("openView", json!({ "id": id, "as": "tab", "args": args, "newTab": false, "after": "self" }))
}

/// `open_tab_beside`, always in a new tab, even where a tab of the view has the same `args`, as a second chat of the same
/// folder does.
pub fn open_new_tab_beside(id: &str, args: &Value) -> Pending<Result<Value, String>> {
    call("openView", json!({ "id": id, "as": "tab", "args": args, "newTab": true, "after": "self" }))
}

/// `open_view_with` as a new tab of this plugin's own view for the agent `caller`, the `context.paneId` of the tool call this
/// plugin is answering (a tab of a page that takes tabs, as `tab-12`): the tab opens right after the caller's tab with it as its
/// opener, and its page draws it (`on_tabs`, `ui::tab_view`). In the Chat view it stays out of sight; in the Terminals view it
/// shows. Resolves to `{ tabId }`. Rejects, so the caller can open the view as it always did, when this plugin isn't answering
/// that caller's tool call now, when the caller isn't a tab, or when its plugin doesn't declare `tabs` in `contributes.ui`.
pub fn open_view_for(id: &str, args: &Value, caller: &str) -> Pending<Result<Value, String>> {
    call("openView", json!({ "id": id, "as": "tab", "args": args, "newTab": true, "for": caller }))
}

/// `wings.openView` for the view `view` of another of Wings' own plugins, as a new tab with `args` for the view to read with
/// `view_args`. Needs `permissions.openViews` naming `"<plugin> <view>"` in the manifest, the other plugin installed and on,
/// and Wings 0.2.59 (older Wings refuse it). Rejects with why when it isn't allowed or the plugin is off, so a caller can fall
/// back. The tab opens in the project on screen, so pass the folder in `args`; `open_plugin_tab_in` names the project.
pub fn open_plugin_tab(plugin: &str, view: &str, args: &Value) -> Pending<Result<Value, String>> {
    call("openView", json!({ "plugin": plugin, "id": view, "as": "tab", "args": args, "newTab": true }))
}

/// `open_plugin_tab` in the project `project_id` (an `id` of `projects`) rather than the one on screen, in the background:
/// the tab is added to that project's tabs, and the project, tab and keyboard on screen stay as they are. Rejects with
/// `no project <id>` for an id Wings doesn't have. Needs Wings 0.2.87; an older Wings ignores `projectId` and opens the tab
/// in the project on screen, and shows it.
pub fn open_plugin_tab_in(plugin: &str, view: &str, project_id: &str, args: &Value) -> Pending<Result<Value, String>> {
    call("openView", json!({ "plugin": plugin, "id": view, "as": "tab", "args": args, "newTab": true, "projectId": project_id }))
}

/// `wings.setProjectSection`: the rows of the plugin's section `section` under the project `project` in the sidebar, or
/// none for null to take the section away.
pub fn set_project_section(project: &str, section: &str, rows: &Value) -> Pending<Result<Value, String>> {
    call("setProjectSection", json!({ "projectId": project, "sectionId": section, "rows": rows }))
}

/// `wings.setSessionParents`: which past sessions belong under another, as a project's threads under the project chat that
/// started them, which Past sessions lists that way. `sessions` is a list of `{ session, parent, title }`, `title` the
/// name to list the session by or null, and takes the place of what the plugin said before. Needs `"user"` in
/// `permissions.transcript`, and Wings 0.2.219: an older Wings rejects it.
pub fn set_session_parents(sessions: &Value) -> Pending<Result<Value, String>> {
    call("setSessionParents", json!({ "sessions": sessions }))
}

/// `wings.blockState`: what the block saved with `set_block_state`, or null.
pub fn block_state() -> Pending<Result<Value, String>> {
    call("blockState", json!({}))
}

/// `wings.setBlockState`: saves any JSON for the block.
pub fn set_block_state(state: &Value) -> Pending<Result<Value, String>> {
    call("setBlockState", json!({ "state": state }))
}

/// Opens `url` in the browser. Nobody waits for it.
pub fn open_url(url: &str) {
    drop(call("openUrl", json!({ "url": url })));
}

/// `wings.openFile`: `path`, the full path of a file in one of your Wings projects, in the editor chosen in Wings'
/// Settings, at `line` where the editor can. Wings opens it only right after your click or key in the page, once per
/// click. Needs Wings 0.2.42. The call goes out now.
pub fn open_file(path: &str, line: Option<u32>) -> Pending<Result<Value, String>> {
    call("openFile", json!({ "path": path, "line": line }))
}

/// `wings.showFile` (Wings 0.2.235): `path`, the full path of a file in one of your Wings projects, in Wings itself, docked
/// beside the tab, at `line` when there is one, with a button that opens it in the editor chosen in Wings' Settings. Wings
/// shows it only right after your click or key in the page, once per click. On an older Wings it is an error. The call goes
/// out now.
pub fn show_file(path: &str, line: Option<u32>) -> Pending<Result<Value, String>> {
    call("showFile", json!({ "path": path, "line": line }))
}

/// An editor Wings found on this computer (`editors`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Editor {
    /// What `open_in_editor` takes.
    pub id: String,
    /// What to show, like "VS Code".
    pub name: String,
}

/// `wings.editors` (Wings 0.2.208): the editors installed on this computer, the one chosen in Wings' Settings first. Empty
/// where there is none, and an error on an older Wings. The call goes out now.
pub fn editors() -> impl Future<Output = Result<Vec<Editor>, String>> + use<> {
    let answer = call("editors", json!({}));
    async move {
        let answer = answer.await?;
        let listed = answer["editors"].as_array().cloned().unwrap_or_default();
        let found = |id: &str| listed.iter().find(|editor| editor["id"] == id).cloned();
        let first = answer["default"].as_str().and_then(found);
        Ok(first
            .into_iter()
            .chain(listed.iter().filter(|editor| editor["id"] != answer["default"]).cloned())
            .filter_map(|editor| Some(Editor { id: editor["id"].as_str()?.to_owned(), name: editor["name"].as_str()?.to_owned() }))
            .collect())
    }
}

/// `wings.openInEditor` (Wings 0.2.208): `path`, the full path of a folder inside one of your Wings projects, in the editor
/// with the id `editor` (from `editors`), else the one chosen in Wings' Settings. Wings opens it only right after your click
/// or key in the page, once per click. The call goes out now.
pub fn open_in_editor(path: &str, editor: Option<&str>) -> Pending<Result<Value, String>> {
    call("openInEditor", json!({ "path": path, "editor": editor }))
}

/// `wings.registerImageFile` (Wings 0.2.161): like `register_image`, but Wings reads the picture from `path`, the full path
/// of a png, jpeg, gif or webp of up to 5 MB anywhere on this computer (judged by its first bytes, not its name). Needs the
/// `localFiles` permission. The answer is an error when the file is missing, too big or not a picture. On an older Wings
/// it is an error too, so a page shows no picture there. The call goes out now.
pub fn register_image_file(id: &str, path: &str) -> Pending<Result<Value, String>> {
    call("registerImageFile", json!({ "id": id, "path": path }))
}

/// `wings.saveImage` (Wings 0.2.205): saves a picture, `data` as the base64 of a png, jpeg, gif or webp of up to 5 MB, as a
/// file in a folder of the system's temporary folder that is the plugin's, and answers the file's full path, so a program
/// that reads files (a subagent) can open a picture the plugin holds only in memory. The same picture is the same file, and
/// a file is removed a day later. Needs the `localFiles` permission. An error on an older Wings. The call goes out now.
pub fn save_image(data: &str) -> Pending<Result<Value, String>> {
    call("saveImage", json!({ "data": data }))
}

/// `wings.openLocalFile` (Wings 0.2.161): opens the file at `path`, anywhere on this computer, in its default app. Needs
/// the `localFiles` permission, and Wings opens it only right after your click or key in the page, once per click. A
/// program or script (an app, a `.command`, a file with the execute bit) is refused: use `reveal_file`. The call goes out now.
pub fn open_local_file(path: &str) -> Pending<Result<Value, String>> {
    call("openLocalFile", json!({ "path": path }))
}

/// `wings.revealFile` (Wings 0.2.161): shows the file at `path` selected in Finder (the file manager elsewhere). Needs the
/// `localFiles` permission, and Wings does it only right after your click or key in the page, once per click. The call
/// goes out now.
pub fn reveal_file(path: &str) -> Pending<Result<Value, String>> {
    call("revealFile", json!({ "path": path }))
}

/// `wings.writeTextFile` (Wings 0.2.173): saves `text` (up to 1 MB) as the file at `path`, its full path, making it when it
/// isn't there. Needs the file's name in the `writeFiles` permission (`CLAUDE.md`), so a plugin saves only the files it
/// was approved for, in any folder; a link is written through only to a file with such a name too. Wings does it only
/// right after your click or key in the page, once per click, and the old file stays if the write fails. On an older
/// Wings it is an error. The call goes out now.
pub fn write_text_file(path: &str, text: &str) -> Pending<Result<Value, String>> {
    call("writeTextFile", json!({ "path": path, "text": text }))
}

/// `wings.openLink`: opens what the plugins' `contributes.links` make of `text`, as a click on that text in a page would,
/// like a pull request's address in the pr-tracker's tab. The whole text must be one link. Wings opens it only right after
/// your click or key in the page, once per click. The call goes out now.
pub fn open_link(text: &str) -> Pending<Result<Value, String>> {
    call("openLink", json!({ "text": text }))
}

/// `wings.pickFiles` for pictures: the system's file picker, `multiple` or one, and each file picked, in order, as a
/// pasted picture comes: its media type and base64, a png, jpeg, gif or webp scaled down to what Claude looks at and within
/// 3.75 MB, or Err with a line that says why it can't be sent (it isn't a picture, can't be read, or would take the pick
/// past 7.5 MB). Wings opens it only right after your click in the page. Cancelled, it gives none. The call goes out now.
pub fn pick_images(multiple: bool) -> impl Future<Output = Result<Vec<Result<(String, String), String>>, String>> {
    let answer = call("pickFiles", json!({ "kinds": ["image"], "multiple": multiple }));
    async move {
        let Value::Array(files) = answer.await? else {
            return Ok(Vec::new());
        };
        // Moved out of the answer, not copied: a picture is megabytes.
        Ok(files
            .into_iter()
            .filter_map(|file| match file {
                Value::Object(mut file) => match (file.remove("mediaType"), file.remove("data"), file.remove("error")) {
                    (Some(Value::String(media_type)), Some(Value::String(data)), _) => Some(Ok((media_type, data))),
                    (_, _, Some(Value::String(error))) => Some(Err(error)),
                    _ => None,
                },
                _ => None,
            })
            .collect())
    }
}

/// `wings.diskUsage`: the tree of `path` as `{ root, floor, entries, restricted, ms }`, kept as the `options` say
/// (`minBytes`, `depth`, `maxEntries`, `reuse`). With `on_progress` it hears how far the scan is, as `{ entries, bytes,
/// path }`. The scan stops when its `stopper` is used, and then fails with "The scan was stopped".
pub fn disk_usage(path: &str, options: &Value, on_progress: Option<Rc<dyn Fn(&Value)>>) -> Search {
    let id = next_id();
    let token = format!("usage-{id}");
    let mut params = options.clone();
    params["path"] = path.into();
    params["token"] = token.clone().into();
    params["stream"] = on_progress.is_some().into();
    if let Some(on_progress) = on_progress {
        OUTPUTS.with(|outputs| outputs.borrow_mut().insert(id, on_progress));
    }
    Search { token, answer: call_as(id, "diskUsage", params) }
}

/// `wings.exec` with `onOutput`: `on_line` hears each line the program prints while it runs, and Wings stops it after
/// `timeout_ms`.
pub fn exec_lines(program: &str, args: &[&str], timeout_ms: u32, on_line: impl Fn(&str) + 'static) -> Pending<Result<Value, String>> {
    let id = next_id();
    OUTPUTS.with(|outputs| outputs.borrow_mut().insert(id, Rc::new(move |line| on_line(line.as_str().unwrap_or_default()))));
    call_as(id, "exec", json!({ "program": program, "args": args, "cwd": null, "timeoutMs": timeout_ms, "stream": true }))
}

/// A program the frame keeps running, from `spawn`. It resolves with `{ code, stderr }` once the program has ended
/// (`code` is null when a signal ended it, and `stderr` is the end of what it printed there). Letting go of it doesn't
/// stop the program.
pub struct Process {
    input: ProcessInput,
    answer: Pending<Result<Value, String>>,
}

impl Process {
    /// What writes to the program and stops it, to keep where a page's handlers reach it.
    pub fn input(&self) -> ProcessInput {
        self.input.clone()
    }
}

impl Future for Process {
    type Output = Result<Value, String>;
    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.answer).poll(cx)
    }
}

#[derive(Clone)]
pub struct ProcessInput(String);

impl ProcessInput {
    /// Writes `text` to the program's input as it is, so a line needs its own `\n`. Writes reach the program in the
    /// order they were made.
    pub fn write(&self, text: &str) -> Pending<Result<Value, String>> {
        call("processWrite", json!({ "token": self.0, "text": text }))
    }

    /// `wings.processArm`: lets the page later write one user message with `text` as its content, word for word, without
    /// a click, from `at` (ms since the epoch) for a day, like a chat's "Continue when it resets". Arming needs your click,
    /// and `None` takes it back. Wings forgets it when it quits. Needs Wings 0.2.93.
    pub fn arm(&self, text: Option<&str>, at: f64) -> Pending<Result<Value, String>> {
        call("processArm", json!({ "token": self.0, "text": text, "at": at }))
    }

    /// `arm` without a click, for Wings' own chat: the one message it continues with after a usage limit, in a session the
    /// person lets go on by itself (`auto_continue`). Needs Wings 0.2.138.
    pub fn arm_by_choice(&self, session: &str, text: &str, at: f64) -> Pending<Result<Value, String>> {
        call("processArm", json!({ "token": self.0, "text": text, "at": at, "session": session }))
    }

    /// Closes the program's input once the writes before it have gone, which tells a program like Claude to finish.
    /// Wings kills it if it is still running 3 s later.
    pub fn stop(&self) {
        drop(call("processStop", json!({ "token": self.0 })));
    }

    /// `wings.processNote`: keeps `note` (up to 1 MB of JSON) with the program, for the page that takes it over after an
    /// update or restart of the plugin (`processes`). With `heard`, the number of lines this page has heard of it, it has
    /// what it needs of those lines: Wings lets go of them, and the page that takes it over hears only the ones after.
    /// Until then Wings keeps what the program printed, up to 16 MB. Not a write. Needs Wings 0.2.42.
    pub fn note(&self, note: &Value, heard: Option<u64>) {
        drop(call("processNote", json!({ "token": self.0, "note": note, "heard": heard })));
    }

    /// `note`, saying which Claude Code session the program goes on with, once it has one: Wings starts no other program
    /// of the plugin on that session while this one runs. Needs Wings 0.2.47; an older Wings keeps the note alone.
    pub fn note_session(&self, note: &Value, heard: Option<u64>, session: Option<&str>) {
        drop(call("processNote", json!({ "token": self.0, "note": note, "heard": heard, "session": session })));
    }
}

/// A program the page before this one, in the same tab (or the main before this one), left running when the plugin was
/// updated or restarted, or Wings itself was.
pub struct Left {
    /// What `adopt` takes it over by.
    pub id: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: String,
    /// What that page kept with it (`ProcessInput::note`), or null.
    pub note: Value,
    /// How many lines it printed past that page's note, which the page that takes it over hears first.
    pub kept: u64,
    /// The Claude Code session it goes on with, when Wings knows it. Needs Wings 0.2.47.
    pub session: Option<String>,
    /// Another program of the plugin goes on with the session `processes_of` asked about: it can't be taken over, and
    /// the session mustn't be started again. Needs Wings 0.2.47.
    pub elsewhere: bool,
}

/// `wings.processes`: the programs this page's tab ran when the plugin was updated or restarted, or Wings was, which
/// Wings kept running for this page to take over with `adopt`. Wings stops each one no page takes over within 30 s (2
/// minutes after Wings restarts), and one the new version's manifest no longer allows. Empty for a page that didn't
/// load in place of another. Needs Wings 0.2.42.
pub async fn processes() -> Result<Vec<Left>, String> {
    processes_of(None).await
}

/// `processes`, and, after them, a `Left` that is `elsewhere` when another program of the plugin, in another tab or left
/// from before Wings restarted, goes on with the Claude Code session `session`. Needs Wings 0.2.47 for that; an older
/// Wings lists only this page's.
pub async fn processes_of(session: Option<&str>) -> Result<Vec<Left>, String> {
    let params = match session {
        Some(session) => json!({ "session": session }),
        None => json!({}),
    };
    let listed = call("processes", params).await?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Ok(listed
        .as_array()
        .into_iter()
        .flatten()
        .map(|left| Left {
            id: text(&left["id"]),
            program: text(&left["program"]),
            args: left["args"].as_array().into_iter().flatten().map(text).collect(),
            cwd: text(&left["cwd"]),
            note: left["note"].clone(),
            kept: left["kept"].as_u64().unwrap_or(0),
            session: left["session"].as_str().map(str::to_owned),
            elsewhere: left["elsewhere"] == true,
        })
        .collect())
}

/// `wings.adopt`: takes over the program `left` (a `Left`'s id), which is then this page's as if it had spawned it.
/// `on_line` hears the lines `kept` names first, in order, then each new one; when Wings let go of some of them for
/// room, a line `{"wingsDropped": n}` comes before them. It resolves when the program ends. Taking it over writes
/// nothing to it. Needs Wings 0.2.42.
pub fn adopt(left: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    let id = next_id();
    let token = format!("process-{id}");
    OUTPUTS.with(|outputs| outputs.borrow_mut().insert(id, Rc::new(on_line)));
    let answer = call_as(id, "adopt", json!({ "from": left, "token": token }));
    Process { input: ProcessInput(token), answer }
}

/// `wings.spawn`: runs a program the manifest's `processes` lists, in the folder `cwd`, which has to be in one of your
/// projects, and keeps it running until it ends, it is stopped, or the frame closes. `input` is what it reads first,
/// sent with its start (empty for nothing): later writes need your click or key. `on_line` hears each line it prints to
/// stdout, in order and none lost: as JSON when the line is JSON, and as a string when it isn't.
pub fn spawn(program: &str, args: &[&str], cwd: &str, input: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    spawn_call(SpawnOptions { account: None, session: None, survive: false }, program, args, cwd, input, on_line)
}

/// The Claude Code account a `spawn` or `exec` runs under, set as `CLAUDE_CONFIG_DIR`. Wings picks the folder from the
/// accounts it knows: a plugin never names one. Needs Wings 0.2.39.
pub struct Account(Value);

impl Account {
    /// The account whose folder holds the transcript of `session`, so `claude --resume` finds it; for a new chat (`None`)
    /// and a session with no transcript yet, the account of the project that holds the program's folder, as a new
    /// terminal there gets. The default account leaves Wings' own environment as it is.
    pub fn of_session(session: Option<&str>) -> Self {
        Account(json!({ "session": session }))
    }

    /// `of_session`, except that a new chat (no `session`, or one with no transcript yet) runs under the account named
    /// `name` from `accounts`, `None` being the default one, instead of its project's. Needs the `claudeAccounts`
    /// permission and Wings 0.2.53.
    pub fn picked(session: Option<&str>, name: Option<&str>) -> Self {
        Account(json!({ "session": session, "pick": { "name": name } }))
    }

    /// `picked`, and a `session` whose transcript is in another account is copied into the picked one, so it goes on
    /// there instead of under the account it ran in. A transcript already in the picked account is kept. Needs the
    /// `claudeAccounts` permission and Wings 0.2.101.
    pub fn picked_bringing(session: Option<&str>, name: Option<&str>) -> Self {
        Account(json!({ "session": session, "pick": { "name": name }, "bring": true }))
    }
}

/// A Claude Code account a plugin may start Claude Code under (`Account::picked`).
#[derive(Clone, Debug, PartialEq)]
pub struct AccountChoice {
    /// Its name, `None` for the default account.
    pub name: Option<String>,
    /// The email of who signed in to it, when its config names one.
    pub email: Option<String>,
    /// Whether its config says someone signed in to it. The sign-in may be gone since.
    pub signed_in: bool,
    /// The account the program asked about in `accounts_under` runs under. Always false from `accounts`, and from a
    /// Wings older than 0.2.54.
    pub current: bool,
    /// The extra usage Anthropic gives the account for a time, if Claude Code has heard of any. Always None from a Wings
    /// older than 0.2.256.
    pub promotion: Option<Promotion>,
}

/// A time in which use counts for less of an account's limits. It can be over or still to start: `is_on` says.
#[derive(Clone, Debug, PartialEq)]
pub struct Promotion {
    /// What it is for a limit it applies to in full, "2x".
    pub label: String,
    /// What it is for one it applies to in part, "Up to 2x".
    pub partial_label: Option<String>,
    /// When it starts and ends, in ms since the epoch.
    pub from: f64,
    pub to: f64,
}

impl Promotion {
    fn read(said: &Value) -> Option<Promotion> {
        let time = |key: &str| said[key].as_str().and_then(crate::format::parse_time);
        Some(Promotion { label: said["label"].as_str()?.to_owned(), partial_label: said["partialLabel"].as_str().map(str::to_owned), from: time("from")?, to: time("to")? })
    }

    /// Whether it runs at `now` (ms).
    pub fn is_on(&self, now: f64) -> bool {
        (self.from..self.to).contains(&now)
    }
}

/// `wings.claudeAccountChoices`: the Claude Code accounts there are, the default one first. Needs the `claudeAccounts`
/// permission and Wings 0.2.53.
pub async fn accounts() -> Result<Vec<AccountChoice>, String> {
    choices(json!({})).await
}

/// `accounts`, with `current` on the one a program started under `account` in the folder `cwd` runs under, as `spawn_as`
/// would start it. Needs Wings 0.2.54 for `current`.
pub async fn accounts_under(account: &Account, cwd: &str) -> Result<Vec<AccountChoice>, String> {
    choices(json!({ "account": account.0, "cwd": cwd })).await
}

async fn choices(params: Value) -> Result<Vec<AccountChoice>, String> {
    let listed = call("claudeAccountChoices", params).await?;
    let text = |value: &Value| value.as_str().map(str::to_owned);
    Ok(listed
        .as_array()
        .into_iter()
        .flatten()
        .map(|account| AccountChoice {
            name: text(&account["name"]),
            email: text(&account["email"]),
            signed_in: account["signedIn"] == true,
            current: account["current"] == true,
            promotion: Promotion::read(&account["promotion"]),
        })
        .collect())
}

/// `spawn` under a Claude Code account.
pub fn spawn_as(account: &Account, program: &str, args: &[&str], cwd: &str, input: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    spawn_call(SpawnOptions { account: Some(account), session: None, survive: false }, program, args, cwd, input, on_line)
}

/// `spawn_as`, run by Wings' terminal server when it runs one, so the program goes on while Wings quits, restarts or
/// updates: the page that opens in this tab in Wings' next run takes it over (`processes`, `adopt`). Only a page of one
/// of Wings' own plugins shown as a tab keeps one; elsewhere, without the server, and in a Wings older than 0.2.47 it
/// runs as `spawn_as` does.
pub fn spawn_surviving(account: &Account, program: &str, args: &[&str], cwd: &str, input: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    spawn_call(SpawnOptions { account: Some(account), session: None, survive: true }, program, args, cwd, input, on_line)
}

/// From the main of a built-in integration plugin (one of Wings' own that declares `sessionProviders`): starts the agent
/// CLI that runs the provider's session `session`, in Wings' terminal server when it runs one, so it goes on while Wings
/// quits, restarts or updates, and the plugin's next main takes it over (`processes`, `adopt`). Its main writes to it
/// without a click. No other program of the plugin may start on `session` while it runs. Anywhere else it runs as
/// `spawn_as` does, or `spawn` without an `account`. Needs Wings 0.2.202.
pub fn spawn_for_session(account: Option<&Account>, session: &str, program: &str, args: &[&str], cwd: &str, input: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    spawn_call(SpawnOptions { account, session: Some(session), survive: true }, program, args, cwd, input, on_line)
}

/// How a `spawn` call starts its program.
struct SpawnOptions<'a> {
    account: Option<&'a Account>,
    session: Option<&'a str>,
    survive: bool,
}

fn spawn_call(options: SpawnOptions<'_>, program: &str, args: &[&str], cwd: &str, input: &str, on_line: impl Fn(&Value) + 'static) -> Process {
    let SpawnOptions { account, session, survive } = options;
    let id = next_id();
    let token = format!("process-{id}");
    OUTPUTS.with(|outputs| outputs.borrow_mut().insert(id, Rc::new(on_line)));
    let input = (!input.is_empty()).then_some(input);
    let account = account.map(|account| &account.0);
    let mut params = json!({ "program": program, "args": args, "cwd": cwd, "token": token, "input": input, "account": account });
    if survive {
        params["survive"] = true.into();
    }
    if let Some(session) = session {
        params["session"] = session.into();
    }
    let answer = call_as(id, "spawn", params);
    Process { input: ProcessInput(token), answer }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{block_on, run_ready};

    /// Answers every call with `Ok(null)` and keeps what was called, in order. A method in `fail` is refused once.
    #[test]
    fn a_window_asks_for_its_size_only_when_given_one() {
        let calls = record(&[]);
        drop(open_window("browser", &json!({ "url": "https://a.b" }), Some((390.0, 844.0))));
        drop(open_window("browser", &json!({}), None));
        assert_eq!(
            *calls.borrow(),
            [
                ("openView".to_owned(), json!({ "id": "browser", "as": "window", "args": { "url": "https://a.b" }, "newTab": false, "width": 390.0, "height": 844.0 })),
                ("openView".to_owned(), json!({ "id": "browser", "as": "window", "args": {}, "newTab": false })),
            ]
        );
    }

    pub(super) fn record(fail: &'static [&'static str]) -> Rc<RefCell<Vec<(String, Value)>>> {
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        let refused = RefCell::new(fail.to_vec());
        testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            let mut refused = refused.borrow_mut();
            match refused.iter().position(|name| *name == method) {
                Some(at) => {
                    refused.remove(at);
                    Err("no pane".into())
                }
                None => Ok(Value::Null),
            }
        });
        calls
    }

    /// `exec_as_opening` asks Wings for the links the program opens, and hands each one Wings sends back to `on_link`; a
    /// line that isn't a link (a printed line comes as a JSON string) is not one.
    #[test]
    fn an_exec_that_catches_links_hands_on_each_link() {
        let calls = record(&[]);
        let opened = Rc::new(RefCell::new(Vec::new()));
        let kept = opened.clone();
        let id = NEXT.with(|next| *next.borrow());
        drop(exec_as_opening(&Account::of_session(None), "/work", "claude", &["auth", "login"], Some(1000), move |link| kept.borrow_mut().push(link.to_owned())));
        assert_eq!(calls.borrow()[0].1["links"], true);
        deliver("output", id, r#"{"link":"https://claude.com/cai/oauth/authorize?x=1"}"#.into());
        deliver("output", id, r#""{\"link\":\"https://elsewhere\"}""#.into());
        assert_eq!(*opened.borrow(), ["https://claude.com/cai/oauth/authorize?x=1"]);
    }

    /// A subagent's transcript is read with its strings cut and the entries it asks for, in one call.
    #[test]
    fn a_subagent_transcript_can_be_read_with_its_strings_cut() {
        let calls = record(&[]);
        drop(subagent_transcript_cut("s1", "a1", &["user"], 10_000, 4_000));
        assert_eq!(
            *calls.borrow(),
            [("transcript".to_owned(), json!({ "sessionId": "s1", "agent": "a1", "types": ["user"], "last": 10_000, "images": "register", "cut": 4_000 }))]
        );
    }

    #[test]
    fn a_pane_listener_that_comes_late_hears_the_last_list() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let listen = |name: &'static str| {
            let heard = heard.clone();
            on_panes(move |list| heard.borrow_mut().push((name, list.len())));
        };
        listen("first");
        deliver("panes", 0, r#"[{"paneId":"1"},{"paneId":"2"}]"#.into());
        listen("late");
        run_ready();
        assert_eq!(*heard.borrow(), [("first", 2), ("late", 2)]);
    }

    #[test]
    fn a_badge_a_pane_already_shows_is_not_sent_again_and_one_the_host_refused_is() {
        let calls = record(&["setBadge"]);
        let badge = json!({ "label": "x" });
        let set = |badge: Value| block_on(async move { set_badge("9", &badge).await });
        assert_eq!(set(badge.clone()), Err("no pane".into()));
        assert_eq!(set(badge.clone()), Ok(()));
        assert_eq!(set(badge.clone()), Ok(()));
        assert_eq!(set(Value::Null), Ok(()));
        assert_eq!(set(Value::Null), Ok(()));
        let sent: Vec<Value> = calls.borrow().iter().map(|(_, params)| params["badge"].clone()).collect();
        assert_eq!(sent, [badge.clone(), badge, Value::Null]);
    }

    #[test]
    fn a_program_asks_for_an_account_only_when_the_page_does() {
        let calls = record(&[]);
        let _plain = spawn("claude", &["-p"], "/repo", "", |_| {});
        let _resumed = spawn_as(&Account::of_session(Some("s1")), "claude", &["-p"], "/repo", "", |_| {});
        drop(exec_as(&Account::of_session(None), "/repo", "claude", &["plugin", "list"], None));
        let sent: Vec<Value> = calls.borrow().iter().map(|(_, params)| params["account"].clone()).collect();
        assert_eq!(sent, [Value::Null, json!({ "session": "s1" }), json!({ "session": null })]);
    }

    #[test]
    fn a_new_chat_picks_its_account_by_name_and_lists_them() {
        let calls = record(&[]);
        let _work = spawn_as(&Account::picked(None, Some("work")), "claude", &["-p"], "/repo", "", |_| {});
        let _default = spawn_as(&Account::picked(Some("s1"), None), "claude", &["-p"], "/repo", "", |_| {});
        let sent: Vec<Value> = calls.borrow().iter().map(|(_, params)| params["account"].clone()).collect();
        assert_eq!(sent, [json!({ "session": null, "pick": { "name": "work" } }), json!({ "session": "s1", "pick": { "name": null } })]);
        testing::answer(|method, _| match method {
            "claudeAccountChoices" => Ok(json!([{ "name": null, "email": "me@home", "signedIn": true }, { "name": "work", "email": null, "signedIn": false }])),
            _ => Ok(Value::Null),
        });
        let listed = block_on(accounts()).unwrap();
        assert_eq!(listed[0], AccountChoice { name: None, email: Some("me@home".into()), signed_in: true, current: false, promotion: None });
        assert_eq!(listed[1].name.as_deref(), Some("work"));
    }

    #[test]
    fn an_accounts_promotion_runs_from_its_start_until_its_end() {
        let said = json!({ "label": "2x", "partialLabel": "Up to 2x", "from": "2026-12-21T19:00:00Z", "to": "2027-01-04T00:00:00Z" });
        let promotion = Promotion::read(&said).unwrap();
        assert_eq!((promotion.label.as_str(), promotion.partial_label.as_deref()), ("2x", Some("Up to 2x")));
        let on = |iso: &str| promotion.is_on(crate::format::parse_time(iso).unwrap());
        assert!(!on("2026-12-21T18:59:59Z") && on("2026-12-21T19:00:00Z") && on("2027-01-03T23:59:59Z") && !on("2027-01-04T00:00:00Z"));
        // None from an older Wings, and none with a time that doesn't read.
        assert_eq!(Promotion::read(&Value::Null), None);
        assert_eq!(Promotion::read(&json!({ "label": "2x", "from": "2026-12-21T19:00:00Z", "to": "soon" })), None);
    }

    #[test]
    fn a_page_takes_over_a_program_it_was_left_by_its_id_under_a_token_of_its_own() {
        testing::answer(|method, params| match method {
            "processes" => Ok(json!([{ "id": "left-0", "token": "process-3", "program": "claude", "args": ["-p"], "cwd": "/repo", "note": { "cut": "u1" }, "kept": 2 }])),
            _ => Ok(params.clone()),
        });
        let left = block_on(processes()).unwrap();
        assert_eq!((left[0].id.as_str(), left[0].args.as_slice(), left[0].kept), ("left-0", &["-p".to_owned()][..], 2));
        assert_eq!(left[0].note, json!({ "cut": "u1" }));
        let calls = record(&[]);
        let taken = adopt(&left[0].id, |_| {});
        taken.input().note(&json!({ "cut": "u2" }), Some(5));
        let sent: Vec<(String, Value)> = calls.borrow().clone();
        let token = sent[0].1["token"].clone();
        assert_eq!(sent[0], ("adopt".to_owned(), json!({ "from": "left-0", "token": token })));
        assert_eq!(sent[1], ("processNote".to_owned(), json!({ "token": token, "note": { "cut": "u2" }, "heard": 5 })));
    }

    #[test]
    fn a_program_that_survives_asks_for_it_and_a_page_asks_whether_a_session_runs() {
        let calls = record(&[]);
        let _plain = spawn_as(&Account::of_session(None), "claude", &["-p"], "/repo", "", |_| {});
        let kept = spawn_surviving(&Account::of_session(Some("s1")), "claude", &["-p", "--resume=s1"], "/repo", "", |_| {});
        kept.input().note_session(&json!({}), None, Some("s1"));
        let sent: Vec<(String, Value)> = calls.borrow().clone();
        assert_eq!(sent[0].1.get("survive"), None, "a spawn that needn't survive is sent as before");
        assert_eq!(sent[1].1["survive"], true);
        assert_eq!(sent[2], ("processNote".to_owned(), json!({ "token": sent[1].1["token"], "note": {}, "heard": null, "session": "s1" })));
        testing::answer(|method, params| match method {
            "processes" => Ok(json!([{ "elsewhere": true, "session": params["session"] }])),
            _ => Ok(Value::Null),
        });
        let left = block_on(processes_of(Some("s1"))).unwrap();
        assert!(left[0].elsewhere);
        assert_eq!(left[0].session.as_deref(), Some("s1"));
    }

    #[test]
    fn a_program_for_a_providers_session_survives_and_names_its_session() {
        let calls = record(&[]);
        let _kept = spawn_for_session(None, "s1", "opencode", &["serve"], "/repo", "", |_| {});
        let sent: Vec<(String, Value)> = calls.borrow().clone();
        assert_eq!((&sent[0].1["survive"], &sent[0].1["session"], &sent[0].1["account"]), (&json!(true), &json!("s1"), &Value::Null));
    }

    #[test]
    fn a_sidebar_label_that_is_the_one_last_sent_is_not_sent_again() {
        let calls = record(&[]);
        set_sidebar_label("tracker", Some("same"), &[]);
        set_sidebar_label("tracker", Some("same"), &[]);
        set_sidebar_label("tracker", None, &[]);
        run_ready();
        let sent: Vec<Value> = calls.borrow().iter().map(|(_, params)| params["label"].clone()).collect();
        assert_eq!(sent, [json!("same"), Value::Null]);
    }

    #[test]
    fn picked_pictures_come_as_their_media_type_and_base64_and_the_rest_say_why() {
        testing::answer(|method, params| {
            assert_eq!((method, params), ("pickFiles", &json!({ "kinds": ["image"], "multiple": true })));
            Ok(json!([{ "mediaType": "image/png", "data": "AAAA" }, { "error": "a.txt isn't a png, jpeg, gif or webp" }, { "mediaType": "image/gif", "data": "BBBB" }]))
        });
        let picked = block_on(pick_images(true)).unwrap();
        assert_eq!(
            picked,
            [Ok(("image/png".to_owned(), "AAAA".to_owned())), Err("a.txt isn't a png, jpeg, gif or webp".to_owned()), Ok(("image/gif".to_owned(), "BBBB".to_owned()))]
        );
    }

    #[test]
    fn an_agent_message_is_answered_with_what_the_page_did_and_a_report_says_the_session_and_account() {
        let calls = record(&[]);
        on_agent_message(|text, submit| match text {
            "busy" => Err("Someone typed into the message box".into()),
            _ => Ok(submit),
        });
        deliver("agentMessage", 3, r#"{"text":"hi","submit":true}"#.into());
        deliver("agentMessage", 4, r#"{"text":"busy","submit":false}"#.into());
        let report = AgentReport { state: "idle", name: "Fix", summary: None, asking: false, session: Some("s1"), account: Some(None), mark: None, opener: None };
        drop(set_agent_report(Some(report)));
        drop(set_agent_report(Some(AgentReport { state: "idle", name: "Fix", summary: None, asking: false, session: None, account: None, mark: None, opener: Some("s0") })));
        assert_eq!(
            *calls.borrow(),
            [
                ("toolDone".to_owned(), json!({ "token": 3, "text": "{\"submitted\":true}", "isError": false })),
                ("toolDone".to_owned(), json!({ "token": 4, "text": "Someone typed into the message box", "isError": true })),
                ("setAgent".to_owned(), json!({ "agent": { "state": "idle", "name": "Fix", "summary": null, "asking": false, "sessionId": "s1", "mark": null, "account": { "name": null } } })),
                ("setAgent".to_owned(), json!({ "agent": { "state": "idle", "name": "Fix", "summary": null, "asking": false, "sessionId": null, "mark": null, "opener": "s0" } })),
            ]
        );
    }

    #[test]
    fn a_view_opened_for_a_caller_asks_for_a_new_tab_for_it_and_the_tabs_are_heard() {
        let calls = record(&[]);
        drop(open_view_for("web", &json!({ "group": "a" }), "tab-12"));
        assert_eq!(calls.borrow()[0], ("openView".to_owned(), json!({ "id": "web", "as": "tab", "args": { "group": "a" }, "newTab": true, "for": "tab-12" })));
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = heard.clone();
        on_tabs(move |tabs| log.borrow_mut().push(tabs.len()));
        deliver("tabs", 0, r#"[{"tab":"5","plugin":"browser","view":"web","title":"Web","icon":"globe"}]"#.into());
        assert_eq!(*heard.borrow(), [1]);
    }

    #[test]
    fn a_page_hears_where_it_is_placed() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = heard.clone();
        on_placed(move |placed, opener| log.borrow_mut().push((placed.to_owned(), opener["title"].clone())));
        deliver("placed", 0, r#"{"placed":"pane"}"#.into());
        deliver("placed", 0, r#"{"placed":"page","opener":{"title":"Fix the orders table","state":"working"}}"#.into());
        assert_eq!(*heard.borrow(), [("pane".to_owned(), Value::Null), ("page".to_owned(), json!("Fix the orders table"))]);
    }

    #[test]
    fn the_projects_tabs_are_heard_and_one_is_shown_or_the_palette_opened() {
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = heard.clone();
        on_project_tabs(move |tabs| log.borrow_mut().push(tabs.len()));
        deliver("projectTabs", 0, r#"[{"tab":"2","kind":"terminal","title":"zsh","state":null,"running":[],"current":false}]"#.into());
        assert_eq!(*heard.borrow(), [1]);
        let calls = record(&[]);
        drop(show_project_tab("2"));
        drop(undock_project_tab("2"));
        drop(close_project_tab("2"));
        drop(open_palette(Some("build")));
        drop(open_palette(None));
        assert_eq!(
            *calls.borrow(),
            [
                ("showProjectTab".to_owned(), json!({ "tab": "2" })),
                ("undockProjectTab".to_owned(), json!({ "tab": "2" })),
                ("closeProjectTab".to_owned(), json!({ "tab": "2" })),
                ("openPalette".to_owned(), json!({ "query": "build" })),
                ("openPalette".to_owned(), json!({ "query": null })),
            ]
        );
    }

    #[test]
    fn a_tab_is_shown_by_its_id() {
        let calls = record(&[]);
        drop(show_tab("13"));
        drop(dock_tab("13"));
        drop(move_to_own_tab());
        drop(move_beside_opener());
        drop(show_opener());
        let asked: Vec<_> = calls.borrow().iter().map(|(method, params)| (method.clone(), params.clone())).collect();
        assert_eq!(
            asked,
            [
                ("showTab".to_owned(), json!({ "tab": "13" })),
                ("placeTab".to_owned(), json!({ "tab": "13", "to": "beside" })),
                ("placeTab".to_owned(), json!({ "to": "own" })),
                ("placeTab".to_owned(), json!({ "to": "beside" })),
                ("placeTab".to_owned(), json!({ "to": "opener" })),
            ]
        );
    }

    #[test]
    fn a_pane_is_read_by_its_id_and_lines_and_a_refusal_comes_through() {
        let calls = record(&["readPane"]);
        assert_eq!(block_on(read_pane("7", 200)), Err("no pane".into()));
        assert_eq!(calls.borrow()[0], ("readPane".to_owned(), json!({ "paneId": "7", "lines": 200 })));
        testing::answer(|_, _| Ok(json!({ "text": "$ make\nok", "cut": true })));
        assert_eq!(block_on(read_pane("7", 200)), Ok(PaneText { text: "$ make\nok".into(), cut: true }));
        testing::answer(|_, _| Ok(Value::Null));
        assert_eq!(block_on(read_pane("7", 200)), Err("readPane answered without text".into()));
    }

    #[test]
    fn a_click_settles_when_every_action_listener_has_with_the_last_error() {
        let calls = record(&[]);
        on_action(|_| async { Err("first".into()) });
        on_action(|_| async { Err("second".into()) });
        on_action(|_| async { Ok(()) });
        deliver("action", 7, r#"{"paneId":"1","actionId":"open"}"#.into());
        run_ready();
        assert_eq!(*calls.borrow(), [("actionDone".to_owned(), json!({ "token": 7, "error": "second" }))]);
    }
}

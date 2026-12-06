//! The main script: it answers the tools, asks the user to allow each port, puts a badge on the pane of a program that is
//! shared, and takes a link down when its port has closed.

use crate::{
    ASK, STATE, approvals,
    shares::{self, Share},
    tools,
    tunnel::{self, Fail},
};
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap},
};
use wings_plugin::{
    host, messages,
    task::{SingleFlight, spawn},
};

/// A port that closes takes its link down within two of these, and only looks are made while something is shared.
const POLL_MS: u32 = 15_000;
/// A badge has buttons for each of its first three links.
const MAX_ACTIONS: usize = 3;

#[derive(Default)]
pub struct State {
    pub panes: Vec<String>,
    /// For each link, the looks in a row its port was gone.
    pub gone: HashMap<String, u32>,
    /// The pane Claude asked from when opentunnel wasn't installed, which shows the Install badge.
    pub install_pane: Option<String>,
}

thread_local! {
    static STATE_OF: RefCell<State> = RefCell::new(State::default());
    /// Looks at the ports. A call while a look is running makes it look once more when it is done.
    static REFRESH: SingleFlight = SingleFlight::new(look);
    /// Whether `opentunnel` was missing the last time a tool ran it, so the modal offers to install it.
    static MISSING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The links being brought up now (port, and when it began in epoch ms): OpenTunnel is making the route.
    static COMING_UP: RefCell<Vec<(u16, i64)>> = const { RefCell::new(Vec::new()) };
}

/// A link for `port` is being brought up while this lives. The plugin line shows it as working.
pub struct ComingUp(u16);

pub fn coming_up(port: u16) -> ComingUp {
    COMING_UP.with(|coming| coming.borrow_mut().push((port, host::now() as i64)));
    changed();
    ComingUp(port)
}

impl Drop for ComingUp {
    fn drop(&mut self) {
        COMING_UP.with(|coming| {
            let mut coming = coming.borrow_mut();
            if let Some(at) = coming.iter().position(|(port, _)| *port == self.0) {
                coming.remove(at);
            }
        });
        changed();
    }
}

fn coming() -> Vec<(u16, i64)> {
    COMING_UP.with(|coming| coming.borrow().clone())
}

/// Notes whether `opentunnel` is missing, and tells the modal when that changed.
pub fn set_missing(missing: bool) {
    if MISSING.with(|was| was.replace(missing)) != missing {
        changed();
    }
}

pub fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE_OF.with(|state| f(&mut state.borrow_mut()))
}

pub fn refresh() -> impl Future<Output = ()> {
    REFRESH.with(|flight| flight.call())
}

/// Tells the modal what waits for an answer and what is shared, and the plugin line in the sidebar what is open.
pub fn changed() {
    messages::publish(STATE, &state_message());
    host::set_dock_status(None, &dock_status(&shares::all(), &coming()));
}

/// What the plugin line in the sidebar shows: how many links are open, and the first three as port and address.
/// A link that is coming up (`coming`: port and start) is a working row with the time since it began.
pub fn dock_status(list: &[Share], coming: &[(u16, i64)]) -> Value {
    let open = json!([{ "id": "open", "label": "Open", "primary": true }]);
    let starting = coming.iter().map(|(port, since)| json!({ "label": format!(":{port}"), "value": "Coming up", "tone": "info", "working": true, "since": since }));
    if list.is_empty() && coming.is_empty() {
        return json!({ "value": "None", "detail": "Nothing shared", "actions": open });
    }
    let host_of = |url: &str| url.trim_start_matches("https://").trim_end_matches('/').chars().take(40).collect::<String>();
    let rows: Vec<Value> = starting
        .chain(list.iter().map(|share| json!({ "label": format!(":{}", share.port), "value": host_of(&share.url) })))
        .take(3)
        .collect();
    let mut status = if list.is_empty() {
        json!({ "value": "Coming up", "tone": "info", "detail": "A link is coming up", "rows": rows, "actions": open })
    } else {
        json!({
            "value": format!("{} open", list.len()),
            "tone": "success",
            "detail": if list.len() == 1 { "1 link open".to_owned() } else { format!("{} links open", list.len()) },
            "rows": rows,
            "actions": open,
        })
    };
    if !coming.is_empty() {
        status["working"] = true.into();
    }
    status
}

/// A click on the plugin line's Open: the Public links view.
fn dock_view(action: &Value) -> Option<&'static str> {
    (action["source"] == "dock" && action["actionId"] == "open").then_some(approvals::VIEW)
}

/// What the modal is told: the asks that wait, the links, and whether OpenTunnel is missing.
pub fn state_message() -> Value {
    let missing = MISSING.with(std::cell::Cell::get);
    json!({ "approvals": approvals::waiting(), "shares": shares::all().iter().map(Share::to_json).collect::<Vec<_>>(), "missing": missing })
}

/// The programs in Wings' terminals that listen on a local port, as (pane, port). None when Wings can't read ports.
pub async fn listening_ports() -> Option<Vec<(String, u16)>> {
    let ports = host::ports().await.ok()?;
    Some(ports.as_array().into_iter().flatten().filter_map(|port| Some((port["paneId"].as_str()?.to_owned(), u16::try_from(port["port"].as_u64()?).ok()?))).collect())
}

/// Removes the routes called `names`, and forgets the links of them that were Wings'. A route that is already gone counts
/// as removed. Gives the names that came down, or what stopped the first one that didn't.
pub async fn take_down(names: &[String]) -> Result<Vec<String>, Fail> {
    let mut ended = Vec::new();
    for name in names {
        match tunnel::run(tunnel::remove_args(name), tunnel::QUICK_MS).await {
            Ok(_) => {}
            Err(Fail::Failed(message)) if tunnel::route_gone(&message) => {}
            Err(fail) => {
                changed();
                return Err(fail);
            }
        }
        shares::forget(std::slice::from_ref(name));
        ended.push(name.clone());
    }
    changed();
    Ok(ended)
}

fn share_badge(list: &[&Share]) -> Value {
    let first = list[0];
    let mut actions = vec![
        json!({ "id": format!("open:{}", first.name), "label": "Open", "primary": true }),
        json!({ "id": "links", "label": "Copy link" }),
        json!({ "id": format!("stop:{}", first.name), "label": "Stop sharing" }),
    ];
    for share in list.iter().take(MAX_ACTIONS).skip(1) {
        actions.push(json!({ "id": format!("open:{}", share.name), "label": format!("Open :{}", share.port) }));
        actions.push(json!({ "id": format!("stop:{}", share.name), "label": format!("Stop :{}", share.port) }));
    }
    json!({
        "label": if list.len() > 1 { format!("Shared :{} +{}", first.port, list.len() - 1) } else { format!("Shared :{}", first.port) },
        "tone": "warning",
        "title": "Anyone with the link can open this",
        "rows": list.iter().take(10).map(|share| json!({ "label": format!(":{}", share.port), "value": share.url })).collect::<Vec<_>>(),
        "actions": actions,
    })
}

fn install_badge() -> Value {
    json!({
        "label": "Install OpenTunnel",
        "tone": "warning",
        "title": "OpenTunnel isn't installed",
        "subtitle": "Share needs it to make a public link.",
        "actions": [{ "id": "install", "label": "Install", "primary": true }],
    })
}

/// Takes down the links whose port closed, and sets the badge of every open pane: the ones whose program is shared get one,
/// the others lose theirs. A badge a pane already shows isn't sent again, and Wings drops the badges of panes that close.
pub async fn look() {
    let listening = listening_ports().await;
    // Wings couldn't read the ports this time: nothing is known, so nothing comes down.
    if let Some(open) = &listening {
        let ports: BTreeSet<u16> = open.iter().map(|(_, port)| *port).collect();
        let plan = with(|state| shares::plan(&shares::all(), &ports, &mut state.gone));
        if !plan.seen.is_empty() {
            shares::mark_seen(&plan.seen);
        }
        // One that can't come down now is asked for again at the next look.
        if !plan.remove.is_empty() {
            drop(take_down(&plan.remove).await);
        }
    }
    let (list, panes, install) = (shares::all(), with(|state| state.panes.clone()), with(|state| state.install_pane.clone()));
    let open = listening.unwrap_or_default();
    for pane in panes {
        let mut here: Vec<&Share> = list.iter().filter(|share| open.iter().any(|(owner, port)| *owner == pane && *port == share.port)).collect();
        here.sort_by_key(|share| share.port);
        let badge = if !here.is_empty() {
            share_badge(&here)
        } else if install.as_deref() == Some(pane.as_str()) {
            install_badge()
        } else {
            Value::Null
        };
        drop(host::set_badge(&pane, &badge).await);
    }
}

async fn on_action(action: Value) -> Result<(), String> {
    if action["source"] == "dock" {
        if let Some(view) = dock_view(&action) {
            host::open_view(view);
        }
        return Ok(());
    }
    let id = action["actionId"].as_str().unwrap_or_default();
    let (kind, name) = id.split_once(':').unwrap_or((id, ""));
    // A click can come from a badge a few seconds old: only act on a link that is still there.
    let share = shares::all().into_iter().find(|share| share.name == name);
    match (kind, share) {
        ("open", Some(share)) => host::call("openUrl", json!({ "url": share.url })).await.map(drop),
        ("stop", Some(share)) => {
            take_down(&[share.name]).await.map_err(|fail| fail.message())?;
            drop(refresh());
            Ok(())
        }
        ("open" | "stop", None) => Err("That link is already gone.".into()),
        ("links", _) => {
            approvals::opened_by_user();
            host::open_view_with(approvals::VIEW, "modal", &Value::Null).await.map(drop)
        }
        ("install", _) => install().await,
        _ => Err("Unknown action".into()),
    }
}

/// Install, on the badge or in the modal: runs the Homebrew command in a terminal tab, where you see it work.
async fn install() -> Result<(), String> {
    host::OpenPane::new().command(tunnel::INSTALL, &[]).open().await?;
    with(|state| state.install_pane = None);
    set_missing(false);
    drop(refresh());
    Ok(())
}

/// The modal's Share: the same path as the `share_port` tool, with the user's own click as the allow. Answers `{ note }`
/// when there is something to tell beside the new link.
async fn share_by_hand(ask: &Value) -> Result<Value, String> {
    let (port, name) = tunnel::parse_form(ask["port"].as_str().unwrap_or_default(), ask["name"].as_str().unwrap_or_default())?;
    let input = json!({ "port": port, "name": name });
    let said = tools::share_port(&input, &json!({}), async |_, _| approvals::Answer::Allow)
        .await
        .map_err(|error| error.replace("call share_port again, it carries on", "press Share again, it carries on"))?;
    let note = said["note"].as_str().unwrap_or_default();
    let unseen = shares::all().iter().any(|share| share.port == port && !share.seen);
    let follow_up = if note.contains("existed before") {
        Some("This link was already there, so Wings won't take it down by itself.".to_owned())
    } else if unseen {
        Some(format!("Wings sees no program listening on port {port} in a terminal. The link stays until you stop it."))
    } else {
        None
    };
    Ok(json!({ "note": follow_up }))
}

/// What the modal asks for: the user's answer to an ask, a link to stop, or OpenTunnel to install.
pub async fn serve(ask: Value) -> Result<Value, String> {
    if ask["op"] == "share" {
        return share_by_hand(&ask).await;
    }
    match ask["op"].as_str().unwrap_or_default() {
        "install" => install().await,
        "answer" => approvals::answer(ask["approval"].as_str().unwrap_or_default(), ask["allow"] == true),
        "stop" => {
            let name = ask["name"].as_str().unwrap_or_default().to_owned();
            if shares::all().iter().any(|share| share.name == name) {
                let done = take_down(&[name]).await.map(drop).map_err(|fail| fail.message());
                drop(refresh());
                done
            } else {
                Err("That link is already gone.".into())
            }
        }
        other => Err(format!("Share's main doesn't do {other}.")),
    }
    .map(|()| Value::Null)
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    messages::answer(ASK, serve);
    messages::publish_on_want(STATE, state_message);
    tools::register_all();
    host::on_panes(|list| {
        with(|state| state.panes = list.iter().filter_map(|pane| pane["paneId"].as_str().map(str::to_owned)).collect());
        if busy() {
            drop(refresh());
        }
    });
    host::on_action(on_action);
    host::set_dock_status(None, &dock_status(&shares::all(), &coming()));
    // Not paused while Wings is in the background: a link has to come down when its program stops, whoever is looking.
    spawn(async {
        loop {
            host::sleep(POLL_MS).await;
            if busy() {
                refresh().await;
            }
        }
    });
}

/// Whether anything needs looking at: a link, or an Install badge.
fn busy() -> bool {
    !shares::all().is_empty() || with(|state| state.install_pane.is_some())
}

#[cfg(test)]
mod dock_tests {
    use super::*;

    fn share(port: u16) -> Share {
        Share { name: format!("n{port}"), port, url: format!("https://n{port}.x.opentunnel.xyz"), seen: true }
    }

    #[test]
    fn with_nothing_shared_it_says_so() {
        let status = dock_status(&[], &[]);
        assert_eq!((status["value"].as_str(), status["detail"].as_str()), (Some("None"), Some("Nothing shared")));
        assert!(status.get("tone").is_none() && status.get("rows").is_none());
        assert_eq!(status["actions"], json!([{ "id": "open", "label": "Open", "primary": true }]));
    }

    #[test]
    fn open_links_show_their_count_in_green_and_up_to_three_as_port_and_address() {
        let one = dock_status(&[share(3000)], &[]);
        assert_eq!((one["value"].as_str(), one["tone"].as_str(), one["detail"].as_str()), (Some("1 open"), Some("success"), Some("1 link open")));
        assert_eq!(one["rows"], json!([{ "label": ":3000", "value": "n3000.x.opentunnel.xyz" }]));
        let many = dock_status(&[share(1), share(2), share(3), share(4)], &[]);
        assert_eq!((many["value"].as_str(), many["detail"].as_str()), (Some("4 open"), Some("4 links open")));
        assert_eq!(many["rows"].as_array().unwrap().len(), 3);
    }

    #[test]
    fn the_icon_works_while_a_link_comes_up_and_not_once_it_is_up_or_failed() {
        let coming = dock_status(&[], &[(3000, 1_000)]);
        assert_eq!(coming["working"], true);
        assert_eq!(coming["rows"], json!([{ "label": ":3000", "value": "Coming up", "tone": "info", "working": true, "since": 1_000 }]));
        let more = dock_status(&[share(1)], &[(3000, 1_000)]);
        assert_eq!((more["working"].as_bool(), more["value"].as_str()), (Some(true), Some("1 open")));
        assert_eq!(more["rows"][0]["working"], true);
        assert_eq!(more["rows"][1]["working"], Value::Null);
        assert_eq!(dock_status(&[share(3000)], &[])["working"], Value::Null);
        assert_eq!(dock_status(&[], &[])["working"], Value::Null);
    }

    #[test]
    fn coming_up_is_held_while_the_guard_lives_and_dropped_with_it() {
        let guard = coming_up(4000);
        assert_eq!(coming().iter().map(|(port, _)| *port).collect::<Vec<_>>(), vec![4000]);
        drop(guard);
        assert!(coming().is_empty());
    }

    #[test]
    fn a_dock_click_on_open_opens_the_public_links_view_and_a_badge_action_does_not() {
        assert_eq!(dock_view(&json!({ "source": "dock", "projectId": null, "actionId": "open" })), Some("share"));
        assert_eq!(dock_view(&json!({ "paneId": "1", "actionId": "open:x" })), None);
    }
}

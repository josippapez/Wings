//! What the strip and the sidebar show, worked out from the sessions and what Claude Code reports.

use crate::{
    CONTEXT_CRITICAL, CONTEXT_WARN, LIMIT_CRITICAL, LIMIT_WARN,
    format::{names, text, until},
    session::{Session, servers},
};
use serde_json::{Value, json};
use std::cell::RefCell;
use wings_plugin::{
    format::{clock, tokens},
    host,
    pace::{self, Pace},
};

#[derive(Default)]
pub struct State {
    /// What `wings.statusline` last answered, or none when it failed.
    pub reported: Option<Value>,
    /// The last limits Claude Code reported, kept in storage so the strip shows them before this run's first reply.
    pub saved_limits: Vec<Value>,
    /// Bytes in use, and all there is.
    pub memory: Option<(f64, f64)>,
    /// When the plugin started, in ms.
    pub started: f64,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

pub fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|state| f(&mut state.borrow_mut()))
}

struct Context {
    percent: f64,
    tokens: f64,
    window: f64,
    cache: Value,
}

/// Claude Code's own numbers once it has reported this run, else the same sum from the transcript.
fn context(state: &State, s: &Session) -> Option<Context> {
    let none = Value::Null;
    let live = state.reported.as_ref().map_or(&none, |reported| &reported["sessions"][&s.id]);
    let (used, window) = (live["usedPercentage"].as_f64(), live["contextWindowSize"].as_f64().filter(|window| *window > 0.0));
    if let (Some(used), Some(window)) = (used, window)
        && live["at"].as_f64().is_some_and(|at| at >= s.started_at)
    {
        let u = &live["currentUsage"];
        let count = |name: &str| u[name].as_f64().unwrap_or(0.0);
        // Claude Code 2.1.336 counts `used` against the auto-compact window, so the share of the whole window is worked out.
        let (tokens, percent) = if u.is_object() {
            let tokens = count("inputTokens") + count("cacheCreationInputTokens") + count("cacheReadInputTokens");
            (tokens, (tokens / window * 100.0).round().min(100.0))
        } else {
            ((used / 100.0 * window).round(), used.round())
        };
        return Some(Context { percent, tokens, window, cache: live["promptCache"].clone() });
    }
    let tokens = s.tokens?;
    let window = s.window.unwrap_or(200_000.0);
    Some(Context { percent: (tokens / window * 100.0).round().min(100.0), tokens, window, cache: Value::Null })
}

/// How long Claude Code has to report a session after the plugin starts: its status line runs every few seconds.
pub const REPORT_WITHIN: f64 = 15_000.0;

/// Whether Claude has replied in the session while its Claude Code has told Wings nothing about this run: its account
/// isn't connected to Wings, so nothing says which account it is or what its limits are.
pub fn silent(state: &State, s: &Session, now: f64) -> bool {
    let reported = |reported: &Value| reported["sessions"][&s.id]["at"].as_f64().is_some_and(|at| at >= s.started_at);
    s.tokens.is_some() && now - state.started > REPORT_WITHIN && state.reported.as_ref().is_some_and(|all| !reported(all))
}

struct Limit {
    percent: f64,
    resets: Option<String>,
    left: Option<String>,
    resets_at: Option<f64>,
    /// Whether the rate so far runs the limit out before the window resets.
    pace: Option<Pace>,
}

impl Limit {
    fn json(&self) -> Value {
        let pace = self.pace.map(|pace| json!({ "tone": pace.tone(), "say": pace.say() }));
        json!({ "percent": self.percent, "resets": self.resets, "left": self.left, "resetsAt": self.resets_at, "pace": pace })
    }

    /// The tone by percent, raised to amber or red when the pace says the limit is close or runs out.
    fn tone(&self) -> &'static str {
        let by_percent = tone(self.percent, LIMIT_WARN, LIMIT_CRITICAL);
        match self.pace.and_then(|pace| pace.tone()) {
            Some("danger") => "danger",
            Some(_) if by_percent != "danger" => "warning",
            _ => by_percent,
        }
    }
}

/// A limit window of `window_ms`, unless it has already reset: Claude Code reports the new one with the next reply.
fn limit(window: &Value, window_ms: f64, now: f64) -> Option<Limit> {
    if !window.is_object() {
        return None;
    }
    let resets_at = window["resetsAt"].as_f64().filter(|at| *at != 0.0);
    // Past its reset the window is empty until the next message starts a new one.
    if resets_at.is_some_and(|at| at * 1000.0 <= now) {
        return Some(Limit { percent: 0.0, resets: None, left: None, resets_at: None, pace: None });
    }
    let percent = window["usedPercentage"].as_f64().unwrap_or(0.0).round();
    Some(Limit {
        percent,
        resets: resets_at.map(|at| until(at, now, false)),
        left: resets_at.map(|at| until(at, now, true)),
        resets_at,
        pace: pace::pace(percent, resets_at.map(|at| at * 1000.0), window_ms, now),
    })
}

fn cache_text(cache: &Value, now: f64) -> Option<String> {
    if !cache.is_object() {
        return None;
    }
    let expires = cache["expiresAt"].as_f64().filter(|at| cache["warm"] == true && at * 1000.0 > now);
    Some(expires.map_or_else(|| "Expired".to_owned(), |at| format!("Warm until {}", clock(at * 1000.0))))
}

/// Each account's limits, newest first: the last report, else the ones saved from an earlier run.
fn all_limits(state: &State) -> Vec<Value> {
    let reported = state.reported.as_ref().and_then(|reported| reported["rateLimits"].as_array()).filter(|limits| !limits.is_empty());
    reported.cloned().unwrap_or_else(|| state.saved_limits.clone())
}

fn tone(percent: f64, warn: f64, critical: f64) -> &'static str {
    if percent >= critical {
        "danger"
    } else if percent >= warn {
        "warning"
    } else {
        "success"
    }
}

/// Wings cuts nothing from a status, it rejects one over its limits, so row text is cut here.
const ROW_VALUE: usize = 200;

/// The strip under a Claude session's terminal, always shown: both usage limits (percent used, then time to reset),
/// the session's context, and a failed MCP server when there is one. The card on hover has the details, a click opens
/// the sidebar.
pub fn pane_status(state: &State, s: &Session, now: f64) -> Value {
    let ctx = context(state, s);
    // The limits of the account the session runs as, named when there is more than one. Before Claude Code has
    // reported the session, the newest account's. For a session it never reports, none: another account's would pass
    // for its own.
    let all = all_limits(state);
    let account = state.reported.as_ref().and_then(|reported| reported["sessions"][&s.id].get("account"));
    let silent = silent(state, s, now);
    let own = if silent { None } else { account.and_then(|account| all.iter().find(|l| l["account"] == *account)).or(all.first()) };
    let (five_hour, seven_day) = own.map_or((None, None), |l| (limit(&l["fiveHour"], pace::FIVE_HOUR_MS, now), limit(&l["sevenDay"], pace::SEVEN_DAY_MS, now)));
    let named = own.filter(|_| all.len() > 1).map(|l| l["account"].as_str().unwrap_or("default").to_owned());

    let all_servers = servers(s);
    let of = |state: &str| all_servers.iter().filter(|x| x["state"] == state).collect::<Vec<_>>();
    let (failed, on, sign_in) = (of("failed"), of("connected"), of("sign-in").len());
    let name = |server: &&Value| server["name"].as_str().unwrap_or_default().to_owned();
    let last_failed: Vec<String> = all_servers.iter().filter(|x| x["lastFailed"] == true).map(|x| name(&x)).collect();
    let cache = ctx.as_ref().and_then(|ctx| cache_text(&ctx.cache, now));
    // Green while there's room, then amber and red, so the line reads at a glance.
    let context_tone = ctx.as_ref().map(|ctx| tone(ctx.percent, CONTEXT_WARN, CONTEXT_CRITICAL));
    // `8% · 4h19m`: usage, then the time until that limit resets. A dash until Claude Code has reported the limit.
    let limit_item = |label: &str, l: &Option<Limit>| match l {
        Some(l) => {
            let left = l.left.as_ref().map(|left| format!(" · {left}")).unwrap_or_default();
            json!({ "label": label, "value": format!("{}%{left}", l.percent), "percent": l.percent.min(100.0), "tone": l.tone() })
        }
        None => json!({ "label": label, "value": "–" }),
    };
    let mut rows: Vec<Value> = Vec::new();
    for (label, l) in [("5-hour limit", &five_hour), ("Weekly limit", &seven_day)] {
        if let Some(l) = l {
            let resets = l.resets.as_ref().map(|resets| format!(", resets in {resets}")).unwrap_or_default();
            let pace = l.pace.map(|pace| format!(" · {}", pace.say())).unwrap_or_default();
            rows.push(json!({ "label": label, "value": format!("{}% used{resets}{pace}", l.percent), "tone": l.tone() }));
        }
    }
    if let Some(account) = &named {
        rows.push(json!({ "label": "Account", "value": account }));
    }
    if silent {
        rows.push(json!({ "label": "Usage limits", "value": "This session's Claude account isn't connected to Wings", "tone": "warning" }));
    } else if !statusline(state) {
        rows.push(json!({ "label": "Usage limits", "value": "After Claude Code's next reply" }));
    }
    rows.push(match &ctx {
        Some(ctx) => json!({ "label": "Context", "value": format!("{} of {} tokens ({}%)", tokens(ctx.tokens), tokens(ctx.window), ctx.percent), "tone": context_tone }),
        None => json!({ "label": "Context", "value": "No reply yet" }),
    });
    if let Some(cache) = cache {
        rows.push(json!({ "label": "Prompt cache", "value": cache }));
    }
    let mut counts = vec![format!("{} connected", on.len())];
    if !failed.is_empty() {
        counts.push(format!("{} failed", failed.len()));
    }
    if sign_in > 0 {
        counts.push(format!("{sign_in} need sign-in"));
    }
    rows.push(json!({ "label": "MCP servers", "value": counts.join(", ") }));
    for server in failed.iter().take(3) {
        let value = match server["error"].as_str().filter(|error| !error.is_empty()) {
            Some(error) => format!("{}: {error}", name(server)),
            None => name(server),
        };
        rows.push(json!({ "label": "Failed", "value": value, "tone": "danger" }));
    }
    if !last_failed.is_empty() {
        rows.push(json!({ "label": "Last call failed", "value": names(&last_failed, 3), "tone": "warning" }));
    }
    let used: Vec<String> = on.iter().filter(|x| x["used"] == true).map(name).collect();
    if !used.is_empty() {
        rows.push(json!({ "label": "MCP used", "value": names(&used, 4) }));
    }
    rows.push(json!({ "label": format!("Skills ({})", s.skills.len()), "value": if s.skills.is_empty() { "None used yet".to_owned() } else { names(&s.skills, 4) } }));
    for row in &mut rows {
        row["value"] = text(&row["value"], ROW_VALUE).into();
    }
    rows.truncate(12);

    let mut items = vec![limit_item("5h", &five_hour), limit_item("wk", &seven_day)];
    items.push(match &ctx {
        Some(ctx) => json!({ "label": "ctx", "value": format!("{}%", ctx.percent), "percent": ctx.percent.min(100.0), "tone": context_tone }),
        None => json!({ "label": "ctx", "value": "–" }),
    });
    if !failed.is_empty() {
        items.push(json!({ "label": "MCP", "value": format!("{} failed", failed.len()), "tone": "danger" }));
    }
    json!({ "items": items, "rows": rows, "open": "hud" })
}

/// What the plugin line in the sidebar shows: the first account's 5-hour limit as its value, with the weekly limit and
/// the reset time as rows. None until Claude Code has reported a limit, which clears it.
pub fn dock_status(state: &State, now: f64) -> Value {
    let all = all_limits(state);
    let Some(account) = all.first() else {
        return Value::Null;
    };
    let Some(five) = limit(&account["fiveHour"], pace::FIVE_HOUR_MS, now) else {
        return Value::Null;
    };
    let value = format!("{}%", five.percent);
    let mut status = json!({
        "value": value,
        "detail": format!("{value} of the 5-hour limit"),
        "actions": [{ "id": "open", "label": "Open", "primary": true }],
    });
    // Quiet below the plugin's own warning level.
    let by_percent = tone(five.percent, LIMIT_WARN, LIMIT_CRITICAL);
    if by_percent != "success" {
        status["tone"] = by_percent.into();
    }
    let mut rows = vec![json!({ "label": "5-hour limit", "value": value, "tone": (by_percent != "success").then_some(by_percent) })];
    if let Some(week) = limit(&account["sevenDay"], pace::SEVEN_DAY_MS, now) {
        let by_percent = tone(week.percent, LIMIT_WARN, LIMIT_CRITICAL);
        rows.push(json!({ "label": "This week", "value": format!("{}%", week.percent), "tone": (by_percent != "success").then_some(by_percent) }));
    }
    if let Some(at) = five.resets_at {
        rows.push(json!({ "label": "Resets at", "value": clock(at * 1000.0) }));
    }
    for row in &mut rows {
        if row["tone"].is_null() {
            row.as_object_mut().map(|row| row.remove("tone"));
        }
    }
    status["rows"] = rows.into();
    status
}

/// What a click on the plugin line's card asks for: the sidebar to open. Badge actions have a pane and are not it.
pub fn dock_view(action: &Value) -> Option<&'static str> {
    (action["source"] == "dock" && action["actionId"] == "open").then_some("hud")
}

/// Without the status line Wings can't get the limits, so the sidebar explains how to turn it on.
fn statusline(state: &State) -> bool {
    state.reported.as_ref().is_some_and(|reported| !all_limits(state).is_empty() || reported["sessions"].as_object().is_some_and(|sessions| !sessions.is_empty()))
}

/// Each account's limits with its name, null for the default one, as the sidebar and the alerts read them.
pub fn limits(state: &State, now: f64) -> Vec<Value> {
    all_limits(state)
        .iter()
        .map(|l| json!({ "account": l["account"], "fiveHour": limit(&l["fiveHour"], pace::FIVE_HOUR_MS, now).map(|l| l.json()), "sevenDay": limit(&l["sevenDay"], pace::SEVEN_DAY_MS, now).map(|l| l.json()) }))
        .collect()
}

/// What the sidebar shows: the account-wide part (usage limits and memory), then the sessions that run in panes,
/// sorted by project. Every session is listed: a broadcast carries up to 1,000,000 bytes.
pub fn snapshot(state: &State, sessions: &[&Session]) -> Value {
    let now = host::now();
    let mut shown = sessions.to_vec();
    shown.sort_by_key(|s| s.project.to_lowercase());
    let sessions: Vec<Value> = shown
        .into_iter()
        .map(|s| {
            let ctx = context(state, s);
            let mut view = json!({
                "id": s.id,
                "project": s.project,
                "name": s.name,
                "focused": s.focused,
                "context": ctx.map(|ctx| json!({ "percent": ctx.percent, "tokens": ctx.tokens, "window": ctx.window, "cache": cache_text(&ctx.cache, now) })),
                "servers": servers(s).into_iter().take(80).collect::<Vec<_>>(),
                "skills": s.skills.iter().take(60).collect::<Vec<_>>(),
            });
            // Left out until Claude Code has reported the session.
            if let Some(account) = state.reported.as_ref().and_then(|reported| reported["sessions"][&s.id].get("account")) {
                view["account"] = account.clone();
            }
            if silent(state, s, now) {
                view["silent"] = true.into();
            }
            view
        })
        .collect();
    let memory = state.memory.map(|(used, total)| json!({ "used": used, "total": total, "percent": (used / total * 100.0).round() }));
    json!({ "overview": { "limits": limits(state, now), "statusline": statusline(state), "memory": memory }, "sessions": sessions })
}

/// The session the sidebar shows: the one in the selected pane, which it follows from pane to pane. `followed` is the
/// last such session, kept while the selected pane runs no Claude. A session picked from the list shows in its place
/// until another pane is selected: `picked` is its id, and what was followed when it was picked. A session that is
/// followed or picked and no longer there shows as none, never as another session's numbers; with none ever followed,
/// the first one is shown.
pub fn shown<'a>(sessions: &'a [Value], followed: Option<&str>, picked: Option<&(String, Option<String>)>) -> Option<&'a Value> {
    let choice = picked.filter(|(_, over)| over.as_deref() == followed).map(|(id, _)| id.as_str()).or(followed);
    match choice {
        Some(choice) => sessions.iter().find(|s| s["id"].as_str() == Some(choice)),
        None => sessions.first(),
    }
}

/// The accounts' limits with the shown session's account first, and whether that account has none: before a session's
/// account has reported its limits, another account's must not pass for them. `account` is none until Claude Code
/// has said which account the session runs as.
pub fn limits_for<'a>(limits: &'a [Value], account: Option<&Value>) -> (Vec<&'a Value>, bool) {
    let Some(account) = account else {
        return (limits.iter().collect(), false);
    };
    let (own, others): (Vec<&Value>, Vec<&Value>) = limits.iter().partition(|l| l["account"] == *account);
    let missing = own.is_empty() && !limits.is_empty();
    (own.into_iter().chain(others).collect(), missing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::session;

    #[test]
    fn the_sidebar_shows_the_session_of_the_selected_pane_and_one_picked_from_the_list_until_another_pane_is_selected() {
        let sessions = [json!({ "id": "a" }), json!({ "id": "b" }), json!({ "id": "c" })];
        let id = |shown: Option<&Value>| shown.map(|s| s["id"].as_str().unwrap().to_owned());
        // Nothing selected yet: the first.
        assert_eq!(id(shown(&sessions, None, None)).as_deref(), Some("a"));
        assert_eq!(id(shown(&sessions, Some("b"), None)).as_deref(), Some("b"));
        // Picked while b's pane was selected: it shows, until the selection moves on.
        let picked = ("c".to_owned(), Some("b".to_owned()));
        assert_eq!(id(shown(&sessions, Some("b"), Some(&picked))).as_deref(), Some("c"));
        assert_eq!(id(shown(&sessions, Some("a"), Some(&picked))).as_deref(), Some("a"));
        // The followed session's pane closed: none, not another's numbers.
        assert_eq!(id(shown(&sessions, Some("gone"), None)), None);
        assert_eq!(shown(&[], Some("a"), None), None);
    }

    fn reported(five: f64, week: f64) -> State {
        State {
            reported: Some(json!({ "rateLimits": [{ "account": null,
                "fiveHour": { "usedPercentage": five, "resetsAt": 3600.0 },
                "sevenDay": { "usedPercentage": week, "resetsAt": 86400.0 } }] })),
            ..State::default()
        }
    }

    #[test]
    fn the_dock_clears_when_no_limit_is_known() {
        assert_eq!(dock_status(&State::default(), 0.0), Value::Null);
    }

    #[test]
    fn the_dock_shows_the_five_hour_limit_quietly_below_the_warning_level() {
        let status = dock_status(&reported(40.0, 48.0), 0.0);
        assert_eq!(status["value"], "40%");
        assert_eq!(status["detail"], "40% of the 5-hour limit");
        assert!(status.get("tone").is_none());
        assert_eq!(status["rows"][0], json!({ "label": "5-hour limit", "value": "40%" }));
        assert_eq!(status["rows"][1], json!({ "label": "This week", "value": "48%" }));
        assert_eq!(status["rows"][2], json!({ "label": "Resets at", "value": "01:00" }));
        assert_eq!(status["actions"], json!([{ "id": "open", "label": "Open", "primary": true }]));
    }

    #[test]
    fn the_dock_turns_amber_then_red_at_the_limit_thresholds() {
        assert_eq!(dock_status(&reported(75.0, 10.0), 0.0)["tone"], "warning");
        let status = dock_status(&reported(91.0, 10.0), 0.0);
        assert_eq!(status["tone"], "danger");
        assert_eq!(status["rows"][0]["tone"], "danger");
    }

    #[test]
    fn a_dock_click_on_open_opens_the_sidebar_and_a_badge_action_does_not() {
        assert_eq!(dock_view(&json!({ "source": "dock", "projectId": null, "actionId": "open" })), Some("hud"));
        assert_eq!(dock_view(&json!({ "paneId": "p1", "actionId": "open" })), None);
        assert_eq!(dock_view(&json!({ "source": "dock", "actionId": "other" })), None);
    }

    #[test]
    fn every_session_is_listed_not_the_first_eight() {
        let sessions: Vec<_> = (0..30).map(|n| session(&format!("s{n:02}"))).collect();
        let views = snapshot(&State::default(), &sessions.iter().collect::<Vec<_>>());
        assert_eq!(views["sessions"].as_array().unwrap().len(), 30);
    }

    #[test]
    fn the_shown_sessions_accounts_limits_come_first_and_another_accounts_never_pass_for_its_own() {
        let limit = |account: Value| json!({ "account": account, "fiveHour": null, "sevenDay": null });
        let both = [limit(Value::Null), limit("work".into())];
        let accounts = |(limits, missing): (Vec<&Value>, bool)| (limits.iter().map(|l| l["account"].clone()).collect::<Vec<_>>(), missing);
        assert_eq!(accounts(limits_for(&both, Some(&"work".into()))), (vec!["work".into(), Value::Null], false));
        assert_eq!(accounts(limits_for(&both, Some(&Value::Null))), (vec![Value::Null, "work".into()], false));
        // Claude Code hasn't said which account the session runs as: the limits as they are.
        assert_eq!(accounts(limits_for(&both, None)), (vec![Value::Null, "work".into()], false));
        assert_eq!(accounts(limits_for(&both[..1], Some(&"work".into()))), (vec![Value::Null], true));
        assert_eq!(accounts(limits_for(&[], Some(&"work".into()))), (vec![], false));
    }

    #[test]
    fn a_session_claude_code_never_reports_shows_no_limits_and_says_its_account_isnt_connected() {
        let (mut quiet, mut loud) = (session("quiet"), session("loud"));
        (quiet.tokens, loud.tokens) = (Some(1000.0), Some(1000.0));
        let limits = json!([{ "account": null, "fiveHour": { "usedPercentage": 40, "resetsAt": null }, "sevenDay": null, "at": 0 }]);
        let state = State { reported: Some(json!({ "rateLimits": limits, "sessions": { "loud": { "account": null, "at": 5 } } })), ..State::default() };
        let later = REPORT_WITHIN + 1.0;
        let strip = |s: &Session, now: f64| {
            let status = pane_status(&state, s, now);
            let warned = status["rows"].as_array().unwrap().iter().any(|row| row["value"] == "This session's Claude account isn't connected to Wings");
            (status["items"][0]["value"].clone(), warned)
        };
        assert_eq!(strip(&quiet, later), ("–".into(), true));
        assert_eq!(strip(&loud, later), ("40%".into(), false));
        // Right after the plugin starts Claude Code hasn't had its turn yet, and before a reply there is nothing to report.
        assert_eq!(strip(&quiet, 1000.0), ("40%".into(), false));
        quiet.tokens = None;
        assert_eq!(strip(&quiet, later), ("40%".into(), false));
        // Wings itself couldn't be asked: nothing is known, so nothing is claimed.
        quiet.tokens = Some(1000.0);
        assert!(!silent(&State::default(), &quiet, later));
    }

    /// A limit used faster than an even pace turns the strip's item and the card's row amber or red, below the percent levels,
    /// and the row says the time to the limit.
    #[test]
    fn a_limit_used_faster_than_an_even_pace_turns_amber_or_red_and_says_when_it_runs_out() {
        let now = 1_000_000_000_000.0;
        // 2.5 hours into the 5-hour window, resets in 2.5 hours; and the week 3.5 days in.
        let five = |used: f64| json!({ "usedPercentage": used, "resetsAt": (now + 2.5 * 3_600_000.0) / 1000.0 });
        let week = json!({ "usedPercentage": 20, "resetsAt": (now + 3.5 * 86_400_000.0) / 1000.0 });
        let strip = |used: f64| {
            let limits = json!([{ "account": null, "fiveHour": five(used), "sevenDay": week, "at": 0 }]);
            let state = State { reported: Some(json!({ "rateLimits": limits, "sessions": {} })), ..State::default() };
            pane_status(&state, &session("s"), now)
        };
        let (calm, close, out) = (strip(30.0), strip(46.0), strip(60.0));
        assert_eq!(calm["items"][0]["tone"], "success");
        assert_eq!(close["items"][0]["tone"], "warning");
        assert_eq!(out["items"][0]["tone"], "danger");
        // The week at 20% a half through is on track.
        assert_eq!(out["items"][1]["tone"], "success");
        let row = |status: &Value| status["rows"][0]["value"].as_str().unwrap().to_owned();
        assert_eq!(row(&out), "60% used, resets in 2h 30m · At this rate you'll hit the limit about 50m before it resets");
        assert!(row(&calm).ends_with("On track: about 60% used by the reset"), "{}", row(&calm));
        assert_eq!(out["rows"][0]["tone"], "danger");
        // What the sidebar is sent carries the pace too.
        let sent = limits(&State { reported: Some(json!({ "rateLimits": [{ "account": null, "fiveHour": five(60.0), "sevenDay": null }], "sessions": {} })), ..State::default() }, now);
        assert_eq!(sent[0]["fiveHour"]["pace"]["tone"], "danger");
    }

    #[test]
    fn the_context_share_is_of_the_whole_window_whatever_claude_code_counts_it_against() {
        let s = session("s");
        // 2.1.336 reports 60% of the auto-compact window for 100k tokens of a 200k window.
        let live = json!({ "usedPercentage": 60, "contextWindowSize": 200000, "at": 0, "currentUsage": { "inputTokens": 90000, "cacheReadInputTokens": 10000 } });
        let state = State { reported: Some(json!({ "sessions": { "s": live } })), ..State::default() };
        let ctx = context(&state, &s).unwrap();
        assert_eq!((ctx.percent, ctx.tokens, ctx.window), (50.0, 100000.0, 200000.0));
    }

    #[test]
    fn the_snapshot_says_which_sessions_pane_is_selected_and_the_account_each_runs_as() {
        let (mut one, mut two) = (session("one"), session("two"));
        one.project = "a".into();
        two.project = "b".into();
        two.focused = true;
        let state = State { reported: Some(json!({ "rateLimits": [], "sessions": { "two": { "account": "work", "at": 0 } } })), ..State::default() };
        let views = snapshot(&state, &[&two, &one]);
        let said: Vec<_> = views["sessions"].as_array().unwrap().iter().map(|s| (s["id"].clone(), s["focused"].clone(), s.get("account").cloned())).collect();
        assert_eq!(said, [("one".into(), false.into(), None), ("two".into(), true.into(), Some("work".into()))]);
    }
}

//! What the plugin line in the sidebar shows: when the next run is, a run that is starting, or a last run that failed.

use crate::schedule::{Schedule, describe_next, next_run};
use serde_json::{Value, json};
use std::cell::RefCell;
use wings_plugin::format::clock;

thread_local! {
    /// The titles of the runs being started right now, with when each began (epoch ms).
    static RUNNING: RefCell<Vec<(String, i64)>> = const { RefCell::new(Vec::new()) };
}

pub fn running() -> Vec<(String, i64)> {
    RUNNING.with(|running| running.borrow().clone())
}

/// A run began (`true`) or its agent has opened (`false`).
pub fn mark_running(title: &str, on: bool) {
    RUNNING.with(|running| {
        let mut running = running.borrow_mut();
        if on {
            running.push((title.to_owned(), wings_plugin::host::now() as i64));
        } else if let Some(at) = running.iter().position(|(t, _)| t == title) {
            running.remove(at);
        }
    });
}

/// `09:00` for a run today, else `Tomorrow 09:00` or `Mon 09:00`.
fn when_text(moment: i64, now: i64) -> String {
    let said = describe_next(moment, now);
    if said.starts_with("in ") || said.starts_with("Today ") { clock(moment as f64) } else { said }
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max { format!("{}…", text.chars().take(max - 1).collect::<String>().trim_end()) } else { text.to_owned() }
}

/// A run that is starting wins, then a schedule whose last run failed, then the next run. None, which clears it, when
/// there is no schedule.
pub fn dock_status(schedules: &[Schedule], running: &[(String, i64)], now: i64) -> Value {
    if schedules.is_empty() {
        return Value::Null;
    }
    let mut upcoming: Vec<(i64, &Schedule)> = schedules.iter().filter(|s| s.enabled).filter_map(|s| next_run(s).map(|at| (at, s))).collect();
    upcoming.sort_by_key(|(at, _)| *at);
    let failed: Vec<&Schedule> = schedules.iter().filter(|s| s.last_run.as_ref().is_some_and(|run| !run.ok)).collect();
    let mut rows: Vec<Value> = Vec::new();
    for (title, since) in running.iter().take(3) {
        rows.push(json!({ "label": cut(title, 40), "value": "Running", "tone": "info", "working": true, "since": since }));
    }
    for s in &failed {
        rows.push(json!({ "label": cut(&s.title(), 40), "value": "Failed", "tone": "danger" }));
    }
    for (at, s) in &upcoming {
        rows.push(json!({ "label": cut(&s.title(), 40), "value": when_text(*at, now) }));
    }
    rows.truncate(3);
    let open = json!([{ "id": "open", "label": "Open", "primary": true }]);
    if let Some((title, _)) = running.first() {
        return json!({ "value": "Running", "tone": "info", "working": true, "detail": format!("{} running", cut(title, 60)), "rows": rows, "actions": open });
    }
    if let Some(s) = failed.first() {
        return json!({ "value": "Failed", "tone": "danger", "detail": format!("{} failed", cut(&s.title(), 60)), "rows": rows, "actions": open });
    }
    match upcoming.first() {
        Some((at, _)) => json!({ "value": format!("Next {}", when_text(*at, now)), "detail": format!("Next run at {}", when_text(*at, now)), "rows": rows, "actions": open }),
        None => json!({ "value": "Paused", "detail": "Nothing is due", "rows": rows, "actions": open }),
    }
}

/// What a click on the plugin line's card asks for: the Schedules view.
pub fn dock_view(action: &Value) -> Option<&'static str> {
    (action["source"] == "dock" && action["actionId"] == "open").then_some("schedules")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::{Agent, Run, RunIn, When};
    use wings_plugin::local_time::{at, testing};

    fn make(name: &str, when: When, anchor: i64, last_run: Option<Run>) -> Schedule {
        Schedule { id: name.into(), name: name.into(), project_id: "p".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "x".into(), when, enabled: true, anchor, last_run }
    }

    fn daily(name: &str, anchor: i64, last_run: Option<Run>) -> Schedule {
        make(name, When::Daily { time: "09:00".into(), days: vec![0, 1, 2, 3, 4, 5, 6] }, anchor, last_run)
    }

    #[test]
    fn it_clears_with_no_schedule() {
        assert_eq!(dock_status(&[], &[], 0), Value::Null);
    }

    #[test]
    fn it_says_when_the_next_run_is() {
        testing::zone(|_| 0);
        let now = at(2026, 5, 4, 6, 0);
        let status = dock_status(&[daily("Nightly cleanup", now, None)], &[], now);
        assert_eq!(status["value"], "Next 09:00");
        assert!(status.get("tone").is_none());
        assert_eq!(status["detail"], "Next run at 09:00");
        assert_eq!(status["rows"], json!([{ "label": "Nightly cleanup", "value": "09:00" }]));
        assert_eq!(status["actions"], json!([{ "id": "open", "label": "Open", "primary": true }]));
    }

    #[test]
    fn a_run_in_progress_shows_as_running_and_a_failed_last_run_as_failed() {
        testing::zone(|_| 0);
        let now = at(2026, 5, 4, 6, 0);
        let failed = Run { at: now - 1000, pane_id: None, ok: false, error: Some("no".into()) };
        let list = [daily("Nightly cleanup", now, Some(failed))];
        let status = dock_status(&list, &[], now);
        assert_eq!((status["value"].as_str(), status["tone"].as_str()), (Some("Failed"), Some("danger")));
        assert_eq!(status["detail"], "Nightly cleanup failed");
        let status = dock_status(&list, &[("Nightly cleanup".into(), now - 5000)], now);
        assert_eq!((status["value"].as_str(), status["tone"].as_str()), (Some("Running"), Some("info")));
        assert_eq!(status["detail"], "Nightly cleanup running");
        // A run that went through is not a failure.
        let fine = Run { at: now, pane_id: None, ok: true, error: None };
        assert_eq!(dock_status(&[daily("a", now, Some(fine))], &[], now)["value"], "Next 09:00");
    }

    #[test]
    fn the_icon_works_and_the_row_counts_from_the_start_while_a_run_is_starting_and_not_after() {
        testing::zone(|_| 0);
        let now = at(2026, 5, 4, 6, 0);
        let list = [daily("Nightly cleanup", now, None)];
        let status = dock_status(&list, &[("Nightly cleanup".into(), now - 5000)], now);
        assert_eq!(status["working"], true);
        assert_eq!(status["rows"][0]["working"], true);
        assert_eq!(status["rows"][0]["since"], now - 5000);
        let idle = dock_status(&list, &[], now);
        assert_eq!(idle["working"], Value::Null);
        assert_eq!(idle["rows"][0]["working"], Value::Null);
    }

    #[test]
    fn it_lists_at_most_three_schedules_soonest_first() {
        testing::zone(|_| 0);
        let now = at(2026, 5, 4, 6, 0);
        let list: Vec<_> = (1..=5).map(|h| make(&format!("s{h}"), When::Every { hours: h }, now, None)).collect();
        let status = dock_status(&list, &[], now);
        let rows = status["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0]["label"], "s1");
    }

    #[test]
    fn a_dock_click_on_open_opens_the_schedules_view_and_nothing_else_does() {
        assert_eq!(dock_view(&json!({ "source": "dock", "projectId": null, "actionId": "open" })), Some("schedules"));
        assert_eq!(dock_view(&json!({ "paneId": "1", "actionId": "open" })), None);
    }
}

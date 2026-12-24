//! What the tools need to add or change a timed schedule: its timing from the tool's fields, and what the user is asked to
//! allow. A timed schedule starts an agent by itself, so an agent can't add one, or change what or when it runs, unless the
//! user allows it.

use crate::schedule::{Agent, Draft, EVERY_HOURS, When, parse_date};
use serde_json::{Value, json};

/// The tools' day names, at their weekday number.
pub const DAY_NAMES: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

#[derive(Default)]
pub struct WhenInput {
    pub every_hours: Option<i64>,
    pub time: Option<String>,
    pub days: Option<Vec<String>>,
    pub date: Option<String>,
}

impl WhenInput {
    pub fn of(input: &Value) -> Self {
        WhenInput {
            every_hours: input["every_hours"].as_i64(),
            time: input["time"].as_str().map(str::to_owned),
            date: input["date"].as_str().map(str::to_owned),
            days: input["days"].as_array().map(|days| days.iter().filter_map(|day| day.as_str().map(str::to_owned)).collect()),
        }
    }
}

/// The timing the tool's fields give, over `current` for a change. `time` without `days` keeps the current days, or is
/// every day for a new one. `date` with `time` is a single run; for a change of one, either alone keeps the other.
/// None when no field is given. Fails with what to fix. Whether a date has passed is `refuse_past`'s to say.
pub fn when_from(input: &WhenInput, current: Option<&When>) -> Result<Option<When>, String> {
    if input.every_hours.is_some() && (input.time.is_some() || input.days.is_some()) {
        return Err("Give every_hours, or time with days, not both.".into());
    }
    if let Some(date) = &input.date {
        if input.every_hours.is_some() || input.days.is_some() {
            return Err("date is for a single run: give it with time, without every_hours or days.".into());
        }
        if parse_date(date).is_none() {
            return Err(format!("date must be a real day written YYYY-MM-DD, like 2026-12-16, this one is {}.", Value::String(date.clone())));
        }
        let kept = match current {
            Some(When::Once { time, .. }) => Some(time),
            _ => None,
        };
        let time = input.time.clone().or_else(|| kept.cloned()).ok_or("date goes with a time of day: give time too.")?;
        return Ok(Some(When::Once { date: date.clone(), time }));
    }
    // A new time for a single run keeps its date.
    if let (Some(When::Once { date, .. }), Some(time), None) = (current, &input.time, &input.days) {
        return Ok(Some(When::Once { date: date.clone(), time: time.clone() }));
    }
    if let Some(hours) = input.every_hours {
        if !EVERY_HOURS.contains(&hours) {
            return Err(format!("every_hours is one of {}.", EVERY_HOURS.map(|h| h.to_string()).join(", ")));
        }
        return Ok(Some(When::Every { hours }));
    }
    let daily = match current {
        Some(When::Daily { time, days }) => Some((time, days)),
        _ => None,
    };
    if input.time.is_none() && input.days.is_none() {
        return Ok(None);
    }
    if input.time.is_none() && daily.is_none() {
        return Err("days goes with a time of day: give time too.".into());
    }
    let time = input.time.clone().or_else(|| daily.map(|(time, _)| time.clone())).unwrap_or_default();
    let days = match &input.days {
        Some(names) => names.iter().map(|name| DAY_NAMES.iter().position(|d| d == name).map_or(-1, |at| at as i64)).collect(),
        None => daily.map_or_else(|| (0..7).collect(), |(_, days)| days.clone()),
    };
    Ok(Some(When::Daily { time, days }))
}

/// A start the user is asked to allow: the ticket, the agent and the prompt it gets once filled in.
#[derive(Clone, PartialEq, Debug)]
pub struct StartAsk {
    pub ticket_id: String,
    pub title: String,
    /// The project it starts in, when that isn't the entry's.
    pub starts_in: Option<String>,
    pub agent: Agent,
    pub prompt: String,
}

#[derive(Clone)]
pub enum What {
    /// A schedule as it is, for a change; none for a new one, and the schedule it would be.
    Schedule { current: Option<Draft>, proposed: Draft },
    Start(StartAsk),
}

/// What the user is asked to allow.
#[derive(Clone)]
pub struct Approval {
    pub id: String,
    /// The agent session that asks, or its pane's project, or none when neither is known.
    pub asker: Option<String>,
    /// The project of the schedule, or of the assigned entry.
    pub project_name: String,
    pub what: What,
}

impl Approval {
    pub fn from_json(value: &Value) -> Option<Self> {
        let start = &value["start"];
        let what = if start.is_object() {
            What::Start(StartAsk {
                ticket_id: start["ticketId"].as_str()?.to_owned(),
                title: start["title"].as_str()?.to_owned(),
                starts_in: start["startsIn"].as_str().map(str::to_owned),
                agent: Agent::from_id(start["agent"].as_str()?)?,
                prompt: start["prompt"].as_str()?.to_owned(),
            })
        } else {
            What::Schedule { current: Draft::from_json(&value["current"]), proposed: Draft::from_json(&value["proposed"])? }
        };
        Some(Approval { id: value["id"].as_str()?.to_owned(), asker: value["asker"].as_str().map(str::to_owned), project_name: value["projectName"].as_str()?.to_owned(), what })
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({ "id": self.id, "asker": self.asker, "projectName": self.project_name });
        match &self.what {
            What::Schedule { current, proposed } => {
                out["current"] = json!(current.as_ref().map(Draft::to_json));
                out["proposed"] = proposed.to_json();
            }
            What::Start(s) => out["start"] = json!({ "ticketId": s.ticket_id, "title": s.title, "startsIn": s.starts_in, "agent": s.agent.id(), "prompt": s.prompt }),
        }
        out
    }
}

/// Whether saving `next` over `prev` changes what runs, where or when. A new name alone doesn't need the user.
pub fn needs_approval(prev: &Draft, next: &Draft) -> bool {
    prev.project_id != next.project_id || prev.agent != next.agent || prev.run_in != next.run_in || prev.prompt != next.prompt || prev.when != next.when
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schedule::{Agent, RunIn};

    fn daily() -> When {
        When::Daily { time: "09:00".into(), days: vec![1, 2, 3, 4, 5] }
    }

    fn time(t: &str) -> WhenInput {
        WhenInput { time: Some(t.into()), ..Default::default() }
    }

    #[test]
    fn a_time_with_no_days_runs_every_day_or_keeps_a_daily_schedules_days() {
        assert_eq!(when_from(&time("09:00"), None).unwrap(), Some(When::Daily { time: "09:00".into(), days: vec![0, 1, 2, 3, 4, 5, 6] }));
        assert_eq!(when_from(&time("18:30"), Some(&daily())).unwrap(), Some(When::Daily { time: "18:30".into(), days: vec![1, 2, 3, 4, 5] }));
        let weekend = WhenInput { days: Some(vec!["sat".into(), "sun".into()]), ..Default::default() };
        assert_eq!(when_from(&weekend, Some(&daily())).unwrap(), Some(When::Daily { time: "09:00".into(), days: vec![6, 0] }));
    }

    #[test]
    fn every_hours_takes_only_the_hours_the_page_offers_and_not_with_a_time() {
        let hours = |n| WhenInput { every_hours: Some(n), ..Default::default() };
        assert_eq!(when_from(&hours(4), Some(&daily())).unwrap(), Some(When::Every { hours: 4 }));
        assert!(when_from(&hours(5), None).unwrap_err().contains("one of 1, 2, 3, 4, 6, 8, 12, 24"));
        assert!(when_from(&WhenInput { every_hours: Some(4), time: Some("09:00".into()), ..Default::default() }, None).unwrap_err().contains("not both"));
        let monday = WhenInput { days: Some(vec!["mon".into()]), ..Default::default() };
        assert!(when_from(&monday, Some(&When::Every { hours: 4 })).unwrap_err().contains("give time too"));
        assert_eq!(when_from(&WhenInput::default(), Some(&daily())).unwrap(), None);
    }

    #[test]
    fn a_date_with_a_time_is_a_single_run_and_not_with_hours_or_days_or_without_a_time() {
        let input = |date: &str, time: Option<&str>| WhenInput { date: Some(date.into()), time: time.map(str::to_owned), ..Default::default() };
        let once = |date: &str, time: &str| When::Once { date: date.into(), time: time.into() };
        assert_eq!(when_from(&input("2026-12-16", Some("09:00")), None).unwrap(), Some(once("2026-12-16", "09:00")));
        assert!(when_from(&input("2026-12-16", None), None).unwrap_err().contains("give time too"));
        let with_days = WhenInput { days: Some(vec!["mon".into()]), ..input("2026-12-16", Some("09:00")) };
        assert!(when_from(&with_days, None).unwrap_err().contains("single run"));
        let with_hours = WhenInput { every_hours: Some(4), date: Some("2026-12-16".into()), ..Default::default() };
        assert!(when_from(&with_hours, None).is_err());
        assert!(when_from(&input("2026-02-30", Some("09:00")), None).unwrap_err().contains("YYYY-MM-DD"));
        assert!(when_from(&input("tomorrow", Some("09:00")), None).is_err());
        // A change to a single run keeps what isn't given.
        let current = once("2026-12-16", "09:00");
        assert_eq!(when_from(&input("2027-01-05", None), Some(&current)).unwrap(), Some(once("2027-01-05", "09:00")));
        assert_eq!(when_from(&time("18:30"), Some(&current)).unwrap(), Some(once("2026-12-16", "18:30")));
    }

    #[test]
    fn only_what_runs_where_or_when_needs_the_users_approval_not_a_new_name() {
        let draft = Draft { name: String::new(), project_id: "p1".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "Check the board.".into(), when: daily() };
        let with = |change: &dyn Fn(&mut Draft)| {
            let mut next = draft.clone();
            change(&mut next);
            needs_approval(&draft, &next)
        };
        assert!(!with(&|d| d.name = "Board".into()));
        assert!(with(&|d| d.prompt = "Delete the board.".into()));
        assert!(with(&|d| d.agent = Agent::OpenCode));
        assert!(with(&|d| d.run_in = RunIn::Chat));
        assert!(with(&|d| d.when = When::Daily { time: "03:00".into(), days: vec![1, 2, 3, 4, 5] }));
    }

    #[test]
    fn an_ask_to_add_or_to_start_reads_back_as_it_was_told_and_a_schedule_ask_keeps_its_old_shape() {
        let draft = Draft { name: String::new(), project_id: "p1".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "Check the board.".into(), when: daily() };
        let schedule = Approval { id: "1".into(), asker: Some("api".into()), project_name: "web".into(), what: What::Schedule { current: None, proposed: draft.clone() } };
        let json = schedule.to_json();
        assert!(json.get("start").is_none());
        assert_eq!(json["proposed"], draft.to_json());
        assert!(matches!(Approval::from_json(&json).unwrap().what, What::Schedule { current: None, proposed } if proposed.prompt == "Check the board."));
        let start = StartAsk { ticket_id: "42".into(), title: "Fix totals".into(), starts_in: Some("web-2".into()), agent: Agent::OpenCode, prompt: "Work on 42.".into() };
        let ask = Approval { id: "2".into(), asker: None, project_name: "web".into(), what: What::Start(start.clone()) };
        assert!(matches!(Approval::from_json(&ask.to_json()).unwrap().what, What::Start(back) if back == start));
    }
}

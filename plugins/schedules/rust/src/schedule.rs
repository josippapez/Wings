//! What a schedule is and when it runs next. All of it is plain date math in local time, so a tick costs nothing and a
//! daily time follows the clock on the wall, through a change to or from summer time.

use serde_json::{Value, json};
use wings_plugin::local_time::{at, local, start_of_day};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Agent {
    Claude,
    OpenCode,
}

impl Agent {
    pub const ALL: [Agent; 2] = [Agent::Claude, Agent::OpenCode];

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|agent| agent.id() == id)
    }

    pub fn id(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::OpenCode => "opencode",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::OpenCode => "OpenCode",
        }
    }

    /// What `openPane` starts, with the prompt as its one argument, and what the manifest's `panes` allows.
    pub fn command(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            // `opencode --help`: --prompt is the first message.
            Agent::OpenCode => "opencode --prompt",
        }
    }
}

/// Where a run opens. Only a Claude Code run can open as a Claude chat; any other agent runs in a terminal.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum RunIn {
    #[default]
    Terminal,
    Chat,
}

impl RunIn {
    pub fn id(self) -> &'static str {
        match self {
            RunIn::Terminal => "terminal",
            RunIn::Chat => "chat",
        }
    }

    /// Anything but "chat" is a terminal, as every schedule saved before this choice existed runs.
    pub fn from_id(id: Option<&str>) -> Self {
        if id == Some("chat") { RunIn::Chat } else { RunIn::Terminal }
    }

    /// What a run of `agent` really uses: the chat is Claude Code's.
    pub fn for_agent(self, agent: Agent) -> Self {
        if agent == Agent::Claude { self } else { RunIn::Terminal }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum When {
    Every { hours: i64 },
    /// `time` is "HH:MM" and `days` are weekday numbers, 0 for Sunday.
    Daily { time: String, days: Vec<i64> },
    /// One run, on `date` ("YYYY-MM-DD") at `time` ("HH:MM"), local time. Once it has started, it is never due again.
    Once { date: String, time: String },
}

impl When {
    pub fn from_json(value: &Value) -> Option<Self> {
        match value["kind"].as_str()? {
            "every" => Some(When::Every { hours: int(&value["hours"])? }),
            "daily" => Some(When::Daily { time: value["time"].as_str()?.to_owned(), days: value["days"].as_array()?.iter().filter_map(int).collect() }),
            "once" => Some(When::Once { date: value["date"].as_str()?.to_owned(), time: value["time"].as_str()?.to_owned() }),
            _ => None,
        }
    }

    pub fn to_json(&self) -> Value {
        match self {
            When::Every { hours } => json!({ "kind": "every", "hours": hours }),
            When::Daily { time, days } => json!({ "kind": "daily", "time": time, "days": days }),
            When::Once { date, time } => json!({ "kind": "once", "date": date, "time": time }),
        }
    }
}

/// A number JS stored, which is a whole one here.
pub fn int(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_f64().map(|n| n as i64))
}

pub fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

#[derive(Clone, PartialEq, Debug)]
pub struct Run {
    pub at: i64,
    /// The pane the agent started in, when it did.
    pub pane_id: Option<String>,
    pub ok: bool,
    pub error: Option<String>,
}

impl Run {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Run { at: int(&value["at"])?, pane_id: value["paneId"].as_str().map(str::to_owned), ok: value["ok"] == true, error: value["error"].as_str().map(str::to_owned) })
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({ "at": self.at, "ok": self.ok });
        if let Some(pane) = &self.pane_id {
            out["paneId"] = pane.clone().into();
        }
        if let Some(error) = &self.error {
            out["error"] = error.clone().into();
        }
        out
    }
}

/// The agent session a wake-up call messages: a run of one sends its prompt there and opens nothing.
#[derive(Clone, PartialEq, Debug)]
pub struct Session {
    pub id: String,
    /// What it was called when the call was set, for the list.
    pub name: Option<String>,
}

impl Session {
    pub fn from_json(value: &Value) -> Option<Self> {
        let id = value["id"].as_str().filter(|id| !id.is_empty())?;
        Some(Session { id: id.to_owned(), name: value["name"].as_str().filter(|name| !name.is_empty()).map(str::to_owned) })
    }

    fn to_json(&self) -> Value {
        json!({ "id": self.id, "name": self.name })
    }

    pub fn label(&self) -> String {
        self.name.as_ref().map_or_else(|| "its session".to_owned(), |name| format!("\u{201c}{name}\u{201d}"))
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Schedule {
    pub id: String,
    /// Left empty, the list shows the start of the prompt.
    pub name: String,
    pub project_id: String,
    pub agent: Agent,
    /// Where a run opens: a terminal, or for Claude Code a Claude chat tab.
    pub run_in: RunIn,
    /// The session it messages, for a wake-up call; none starts an agent.
    pub wakes: Option<Session>,
    pub prompt: String,
    pub when: When,
    pub enabled: bool,
    /// Where the next run is counted from: when it was saved, resumed or last started, or when Wings started and found it overdue.
    pub anchor: i64,
    pub last_run: Option<Run>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Draft {
    pub name: String,
    pub project_id: String,
    pub agent: Agent,
    pub run_in: RunIn,
    pub wakes: Option<Session>,
    pub prompt: String,
    pub when: When,
}

impl Schedule {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Schedule {
            id: value["id"].as_str()?.to_owned(),
            name: text(&value["name"]),
            project_id: text(&value["projectId"]),
            agent: Agent::from_id(value["agent"].as_str()?)?,
            run_in: RunIn::from_id(value["runIn"].as_str()),
            wakes: Session::from_json(&value["wakes"]),
            prompt: text(&value["prompt"]),
            when: When::from_json(&value["when"])?,
            enabled: value["enabled"] != false,
            anchor: int(&value["anchor"])?,
            last_run: Run::from_json(&value["lastRun"]),
        })
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({
            "id": self.id, "name": self.name, "projectId": self.project_id, "agent": self.agent.id(), "prompt": self.prompt,
            "when": self.when.to_json(), "enabled": self.enabled, "anchor": self.anchor,
        });
        if self.run_in == RunIn::Chat {
            out["runIn"] = self.run_in.id().into();
        }
        if let Some(session) = &self.wakes {
            out["wakes"] = session.to_json();
        }
        if let Some(run) = &self.last_run {
            out["lastRun"] = run.to_json();
        }
        out
    }

    pub fn draft(&self) -> Draft {
        Draft { name: self.name.clone(), project_id: self.project_id.clone(), agent: self.agent, run_in: self.run_in, wakes: self.wakes.clone(), prompt: self.prompt.clone(), when: self.when.clone() }
    }
}

impl Draft {
    pub fn from_json(value: &Value) -> Option<Self> {
        Some(Draft {
            name: text(&value["name"]),
            project_id: text(&value["projectId"]),
            agent: Agent::from_id(value["agent"].as_str()?)?,
            run_in: RunIn::from_id(value["runIn"].as_str()),
            wakes: Session::from_json(&value["wakes"]),
            prompt: text(&value["prompt"]),
            when: When::from_json(&value["when"])?,
        })
    }

    pub fn to_json(&self) -> Value {
        let mut out = json!({ "name": self.name, "projectId": self.project_id, "agent": self.agent.id(), "prompt": self.prompt, "when": self.when.to_json() });
        if self.run_in == RunIn::Chat {
            out["runIn"] = self.run_in.id().into();
        }
        if let Some(session) = &self.wakes {
            out["wakes"] = session.to_json();
        }
        out
    }
}

pub const EVERY_HOURS: [i64; 8] = [1, 2, 3, 4, 6, 8, 12, 24];
pub const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
/// `Date.getDay()` for each of `DAYS`.
pub const DAY_NUMBERS: [i64; 7] = [1, 2, 3, 4, 5, 6, 0];
/// The longest prompt of a run in a terminal: the host passes `openPane` args up to 4 KB together.
pub const MAX_PROMPT_BYTES: usize = 4000;
/// The longest prompt of a run in the Claude chat, in characters: the chat tab gets it as an arg, no shell reads it.
pub const MAX_CHAT_PROMPT_CHARS: usize = 20_000;

/// The longest message of a wake-up call, in bytes: Wings takes 8 KB, and what says what it is goes before it.
pub const MAX_WAKE_BYTES: usize = 7_500;

const HOUR: i64 = 3_600_000;
/// How long a wake-up call that can't get in (the agent waits on a prompt, you are typing, its chat isn't open yet) is
/// tried again before it fails.
const HOLD_MS: i64 = HOUR;
/// A run that starts later than this after its time was held up (the Mac slept), so the next one counts from now.
const LATE_MS: i64 = 120_000;

/// "HH:MM" as `[01]\d|2[0-3]` and `[0-5]\d`.
pub fn time_ok(time: &str) -> bool {
    let b = time.as_bytes();
    b.len() == 5 && b[2] == b':' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit) && b[0] <= b'2' && (b[0] != b'2' || b[1] <= b'3') && b[3] <= b'5'
}

/// "YYYY-MM-DD" as a date the calendar has, as year, month and day.
pub fn parse_date(date: &str) -> Option<(i64, u32, i64)> {
    let b = date.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !b[..4].iter().chain(&b[5..7]).chain(&b[8..]).all(u8::is_ascii_digit) {
        return None;
    }
    let (year, month, day): (i64, u32, i64) = (date[..4].parse().ok()?, date[5..7].parse().ok()?, date[8..].parse().ok()?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let longest = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    (1..=longest).contains(&day).then_some((year, month, day))
}

/// The moment a once schedule is set for, or none when its date or time isn't one.
fn once_moment(date: &str, time: &str) -> Option<i64> {
    let (year, month, day) = parse_date(date)?;
    time_ok(time).then(|| {
        let (hh, mm) = clock_of(time);
        at(year, month, day, hh, mm)
    })
}

/// Fails for a once schedule whose moment has passed: it would never run.
pub fn refuse_past(when: &When, now: i64) -> Result<(), String> {
    match when {
        When::Once { date, time } if once_moment(date, time).is_some_and(|moment| moment <= now) => Err("That date and time have passed. Pick a later one.".into()),
        _ => Ok(()),
    }
}

fn clock_of(time: &str) -> (u32, u32) {
    let (hours, minutes) = time.split_once(':').unwrap_or_default();
    (hours.parse().unwrap_or(0), minutes.parse().unwrap_or(0))
}

/// When the schedule runs next, in ms, or none when no day is picked.
pub fn next_run(s: &Schedule) -> Option<i64> {
    let (time, days) = match &s.when {
        When::Every { hours } => return Some(s.anchor + hours * HOUR),
        When::Once { date, time } => return once_moment(date, time).filter(|moment| *moment > s.anchor),
        When::Daily { time, days } => (time, days),
    };
    if days.is_empty() {
        return None;
    }
    let (hh, mm) = clock_of(time);
    let from = local(s.anchor);
    (0..=7).map(|i| at(from.year, from.month, i64::from(from.day) + i, hh, mm)).find(|moment| *moment > s.anchor && days.contains(&i64::from(local(*moment).weekday)))
}

/// The time a run is due, or none while the schedule is paused or not yet there.
pub fn due_at(s: &Schedule, now: i64) -> Option<i64> {
    if !s.enabled {
        return None;
    }
    next_run(s).filter(|at| *at <= now)
}

/// The schedule once the run due at `due` has been claimed: it can't be due at `due` again.
pub fn claim(s: &Schedule, due: i64, now: i64) -> Schedule {
    Schedule { anchor: if now - due < LATE_MS { due } else { now }, ..s.clone() }
}

/// Whether the wake-up call due at `due` is still worth another try at `now`, when Wings has run since `started`: one that
/// came due while Wings was closed has its time from then, since its session opens again only then.
pub fn holds(due: i64, started: i64, now: i64) -> bool {
    now - due.max(started) < HOLD_MS
}

/// The once schedule `minutes` from `now`, on the minute after it: a schedule has no seconds.
pub fn in_minutes(minutes: i64, now: i64) -> When {
    let moment = (now + minutes * 60_000 + 59_999) / 60_000 * 60_000;
    let d = local(moment);
    When::Once { date: format!("{:04}-{:02}-{:02}", d.year, d.month, d.day), time: format!("{:02}:{:02}", d.hour, d.minute) }
}

/// On start, a schedule that came due while Wings was closed counts from now: nothing is made up. A once schedule is the
/// exception: its moment doesn't come again, so it runs at the first tick instead of being lost.
pub fn on_start(s: &Schedule, now: i64) -> Schedule {
    if due_at(s, now).is_none() || matches!(s.when, When::Once { .. }) { s.clone() } else { Schedule { anchor: now, ..s.clone() } }
}

/// A once schedule whose run for its moment started without a problem: it never runs again, so it leaves the list. One
/// that failed, or ran with a note (a chat that fell back to a terminal), stays to show why.
pub fn finished(s: &Schedule) -> bool {
    let When::Once { date, time } = &s.when else { return false };
    let Some(moment) = once_moment(date, time) else { return false };
    s.last_run.as_ref().is_some_and(|run| run.ok && run.error.is_none() && run.at >= moment)
}

pub fn name_of(name: &str, prompt: &str) -> String {
    let name = name.trim();
    if !name.is_empty() {
        return name.to_owned();
    }
    // A chat run's prompt keeps its line breaks, which a title doesn't.
    let prompt = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
    let prompt = prompt.as_str();
    if prompt.chars().count() > 48 { format!("{}…", prompt.chars().take(47).collect::<String>().trim_end()) } else { prompt.to_owned() }
}

impl Schedule {
    /// When it runs, and for a wake-up call what it is.
    pub fn what(&self) -> String {
        match &self.wakes {
            Some(session) => format!("Wake-up call for {} · {}", session.label(), describe_when(&self.when)),
            None => describe_when(&self.when),
        }
    }

    pub fn title(&self) -> String {
        name_of(&self.name, &self.prompt)
    }
}

/// The prompt as the run takes it. In a terminal, as `openPane` takes it: one line, and nothing a shell or the agent's own
/// flags could read. In the Claude chat, as typed (line breaks kept) up to `MAX_CHAT_PROMPT_CHARS`: the chat tab gets it
/// as an arg, and it is sent as the chat's first message. Fails with what the form shows.
pub fn clean_prompt(raw: &str, run_in: RunIn) -> Result<String, String> {
    if run_in == RunIn::Chat {
        let prompt = raw.replace("\r\n", "\n");
        let prompt = prompt.trim();
        if prompt.is_empty() {
            return Err("Write what the agent should do.".into());
        }
        if prompt.chars().count() > MAX_CHAT_PROMPT_CHARS {
            return Err("The prompt is too long. Keep it under 20,000 characters.".into());
        }
        return Ok(prompt.to_owned());
    }
    let mut one = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_control() && c.is_ascii() {
            one.truncate(one.trim_end_matches(char::is_whitespace).len());
            while chars.next_if(|next| next.is_whitespace() || (next.is_control() && next.is_ascii())).is_some() {}
            one.push(' ');
        } else {
            one.push(c);
        }
    }
    let prompt = one.trim();
    if prompt.is_empty() {
        return Err("Write what the agent should do.".into());
    }
    if prompt.starts_with('-') {
        return Err("The prompt can't start with a dash. Begin it with a word.".into());
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err("The prompt is too long. Keep it under 4 KB.".into());
    }
    Ok(prompt.to_owned())
}

/// A wake-up call's message: its lines are kept, and what could drive the agent's prompt is not.
fn clean_message(raw: &str) -> Result<String, String> {
    let message: String = raw.replace("\r\n", "\n").chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t')).collect();
    let message = message.trim();
    if message.is_empty() {
        return Err("Write what the session should be told.".into());
    }
    if message.len() > MAX_WAKE_BYTES {
        return Err("The message is too long. Keep it under 7 KB.".into());
    }
    Ok(message.to_owned())
}

/// A draft that is safe to save, or the reason it isn't.
pub fn clean_draft(d: &Draft) -> Result<Draft, String> {
    if d.project_id.is_empty() {
        return Err("Pick a project.".into());
    }
    let when = match &d.when {
        When::Every { hours } => {
            if !EVERY_HOURS.contains(hours) {
                return Err("Pick how many hours.".into());
            }
            When::Every { hours: *hours }
        }
        When::Daily { time, days } => {
            if !time_ok(time) {
                return Err("Pick a time of day.".into());
            }
            let mut picked: Vec<i64> = Vec::new();
            for day in days {
                if DAY_NUMBERS.contains(day) && !picked.contains(day) {
                    picked.push(*day);
                }
            }
            picked.sort_by_key(|day| DAY_NUMBERS.iter().position(|n| n == day));
            if picked.is_empty() {
                return Err("Pick at least one day.".into());
            }
            When::Daily { time: time.clone(), days: picked }
        }
        When::Once { date, time } => {
            if parse_date(date).is_none() {
                return Err("Write the date as YYYY-MM-DD, like 2026-12-16.".into());
            }
            if !time_ok(time) {
                return Err("Pick a time of day.".into());
            }
            When::Once { date: date.clone(), time: time.clone() }
        }
    };
    Ok(Draft { name: d.name.trim().chars().take(80).collect(), project_id: d.project_id.clone(), agent: d.agent, run_in: d.run_in.for_agent(d.agent), wakes: d.wakes.clone(), prompt: if d.wakes.is_some() { clean_message(&d.prompt)? } else { clean_prompt(&d.prompt, d.run_in.for_agent(d.agent))? }, when })
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// "16 Dec 2026".
fn describe_date(year: i64, month: u32, day: i64) -> String {
    format!("{day} {} {year}", MONTHS[month as usize - 1])
}

/// "16 Dec 2026, 09:00", the wall clock at `moment`.
pub fn describe_moment(moment: i64) -> String {
    let d = local(moment);
    format!("{}, {:02}:{:02}", describe_date(d.year, d.month, i64::from(d.day)), d.hour, d.minute)
}

/// "in 25 min" up to tomorrow, then "in 12 days", "in 4 months" or "in 3 years": a weekday and a clock would hide how far
/// off a one-off date is.
pub fn describe_once_next(moment: i64, now: i64) -> String {
    let days = ((start_of_day(moment) - start_of_day(now)) as f64 / (24 * HOUR) as f64).round();
    match days {
        ..2.0 => describe_next(moment, now),
        ..60.0 => format!("in {days} days"),
        ..730.0 => format!("in {} months", (days / 30.44).round()),
        _ => format!("in {} years", (days / 365.25).round()),
    }
}

pub fn describe_when(when: &When) -> String {
    let (time, days) = match when {
        When::Every { hours } => return if *hours == 1 { "Every hour".into() } else { format!("Every {hours} hours") },
        When::Once { date, time } => return parse_date(date).map_or_else(|| format!("Once, {date} at {time}"), |(y, m, d)| format!("Once, {} at {time}", describe_date(y, m, d))),
        When::Daily { time, days } => (time, days),
    };
    let picked: Vec<i64> = DAY_NUMBERS.iter().copied().filter(|n| days.contains(n)).collect();
    let names = if picked.len() == 7 {
        "Every day".to_owned()
    } else if picked.len() == 5 && picked.iter().all(|n| (1..=5).contains(n)) {
        "Weekdays".to_owned()
    } else {
        picked.iter().map(|n| DAYS[DAY_NUMBERS.iter().position(|d| d == n).unwrap_or(0)]).collect::<Vec<_>>().join(", ")
    };
    format!("{names} at {time}")
}

/// "in 25 min", "in 3 h", "Today 18:00", "Tomorrow 09:00", "Mon 09:00".
pub fn describe_next(moment: i64, now: i64) -> String {
    let wait = moment - now;
    if wait < 60_000 {
        return "in under a minute".into();
    }
    if wait < HOUR {
        return format!("in {} min", (wait as f64 / 60_000.0).round());
    }
    if wait < 12 * HOUR {
        return format!("in {} h", (wait as f64 / HOUR as f64).round());
    }
    let d = local(moment);
    let days = ((start_of_day(moment) - start_of_day(now)) as f64 / (24 * HOUR) as f64).round() as i64;
    let clock = format!("{:02}:{:02}", d.hour, d.minute);
    match days {
        0 => format!("Today {clock}"),
        1 => format!("Tomorrow {clock}"),
        _ => format!("{} {clock}", DAYS[DAY_NUMBERS.iter().position(|n| *n == i64::from(d.weekday)).unwrap_or(0)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wings_plugin::local_time::testing;

    /// Summer time starts on Sunday 2026-03-29 here, so a day is 23 hours long once.
    fn zagreb() {
        let (start, end) = (at_utc(2026, 3, 29), at_utc(2026, 10, 25));
        testing::zone(move |ms| if (start as f64..end as f64).contains(&ms) { 120 } else { 60 });
    }

    fn at_utc(year: i64, month: u32, day: i64) -> i64 {
        // 01:00 UTC, as the clock goes forward and back.
        (days(year, month, day) * 24 + 1) * HOUR
    }

    fn days(year: i64, month: u32, day: i64) -> i64 {
        // Days since 1970 of a date in 2026, from the 4th of May's 20_577.
        let may4 = 20_577;
        let before: [i64; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
        assert_eq!(year, 2026);
        may4 + (before[month as usize - 1] + day - 1) - (before[4] + 3)
    }

    fn t(y: i64, m: u32, d: i64, h: u32, min: u32) -> i64 {
        at(y, m, d, h, min)
    }

    fn make(when: When, anchor: i64) -> Schedule {
        Schedule { id: "a".into(), name: String::new(), project_id: "p".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "Review".into(), when, enabled: true, anchor, last_run: None }
    }

    fn daily(time: &str, days: &[i64]) -> When {
        When::Daily { time: time.into(), days: days.to_vec() }
    }

    const ALL: [i64; 7] = [0, 1, 2, 3, 4, 5, 6];

    #[test]
    fn every_n_hours_counts_from_the_anchor_across_midnight() {
        zagreb();
        let s = make(When::Every { hours: 6 }, t(2026, 5, 4, 21, 15));
        assert_eq!(next_run(&s), Some(t(2026, 5, 5, 3, 15)));
        assert_eq!(due_at(&s, t(2026, 5, 5, 3, 14)), None);
        assert_eq!(due_at(&s, t(2026, 5, 5, 3, 15)), Some(t(2026, 5, 5, 3, 15)));
    }

    #[test]
    fn daily_runs_at_the_time_on_the_chosen_days_and_skips_the_others() {
        zagreb();
        // 2026-05-04 is a Monday. Only Mon and Thu: after Monday's 09:00 comes Thursday's.
        let s = make(daily("09:00", &[1, 4]), t(2026, 5, 4, 9, 0));
        assert_eq!(next_run(&s), Some(t(2026, 5, 7, 9, 0)));
        // Before today's time it runs today; after it, the next day picked.
        assert_eq!(next_run(&Schedule { anchor: t(2026, 5, 4, 8, 59), ..s.clone() }), Some(t(2026, 5, 4, 9, 0)));
        assert_eq!(next_run(&Schedule { anchor: t(2026, 5, 7, 9, 1), ..s }), Some(t(2026, 5, 11, 9, 0)));
        // Late evening to the next morning, over midnight.
        assert_eq!(next_run(&make(daily("00:30", &ALL), t(2026, 5, 4, 23, 50))), Some(t(2026, 5, 5, 0, 30)));
        assert_eq!(next_run(&make(daily("09:00", &[]), 0)), None);
    }

    #[test]
    fn daily_follows_the_clock_on_the_wall_through_the_change_to_summer_time() {
        zagreb();
        let s = make(daily("09:00", &ALL), t(2026, 3, 28, 9, 0));
        assert_eq!(next_run(&s), Some(t(2026, 3, 29, 9, 0)));
        assert_eq!(next_run(&s).unwrap() - s.anchor, 23 * HOUR);
        // 02:30 doesn't exist on the 29th: it runs once that day, not twice and not never.
        let skipped = next_run(&make(daily("02:30", &ALL), t(2026, 3, 28, 2, 30))).unwrap();
        assert_eq!(local(skipped).day, 29);
        assert_eq!(next_run(&make(daily("02:30", &ALL), skipped)), Some(t(2026, 3, 30, 2, 30)));
    }

    #[test]
    fn a_paused_schedule_is_never_due() {
        zagreb();
        let s = Schedule { enabled: false, ..make(When::Every { hours: 1 }, t(2026, 5, 4, 8, 0)) };
        assert_eq!(due_at(&s, t(2026, 5, 4, 20, 0)), None);
    }

    #[test]
    fn a_due_time_starts_once_claiming_it_moves_the_schedule_past_it() {
        zagreb();
        let s = make(When::Every { hours: 2 }, t(2026, 5, 4, 8, 0));
        let due = due_at(&s, t(2026, 5, 4, 10, 0) + 20_000).unwrap();
        assert_eq!(due, t(2026, 5, 4, 10, 0));
        let claimed = claim(&s, due, t(2026, 5, 4, 10, 0) + 20_000);
        // The next tick, and a second frame reading the claimed schedule, find nothing due.
        assert_eq!(due_at(&claimed, t(2026, 5, 4, 10, 0) + 50_000), None);
        // On time, the next run keeps the schedule's rhythm.
        assert_eq!(next_run(&claimed), Some(t(2026, 5, 4, 12, 0)));
        // Started late (the Mac slept), the next run counts from now instead of firing again at once.
        let late = claim(&s, due, t(2026, 5, 4, 15, 0));
        assert_eq!(due_at(&late, t(2026, 5, 4, 15, 1)), None);
        assert_eq!(next_run(&late), Some(t(2026, 5, 4, 17, 0)));
    }

    #[test]
    fn a_schedule_that_came_due_while_wings_was_closed_isnt_made_up() {
        zagreb();
        let s = make(daily("09:00", &ALL), t(2026, 5, 4, 9, 0));
        let now = t(2026, 5, 6, 12, 0);
        assert!(due_at(&s, now).is_some());
        let started = on_start(&s, now);
        assert_eq!(due_at(&started, now), None);
        assert_eq!(next_run(&started), Some(t(2026, 5, 7, 9, 0)));
        // One that isn't due yet keeps its time.
        let waiting = make(When::Every { hours: 12 }, t(2026, 5, 6, 8, 0));
        assert_eq!(on_start(&waiting, now), waiting);
    }

    fn once(date: &str, time: &str) -> When {
        When::Once { date: date.into(), time: time.into() }
    }

    #[test]
    fn a_once_schedule_is_due_from_its_moment_and_never_again_after_it_ran() {
        zagreb();
        let moment = t(2026, 12, 16, 9, 0);
        let s = make(once("2026-12-16", "09:00"), t(2026, 11, 18, 12, 0));
        assert_eq!(next_run(&s), Some(moment));
        assert_eq!(due_at(&s, moment - 1), None);
        assert_eq!(due_at(&s, moment), Some(moment));
        // Wings was closed at that moment: the first tick after it still runs it, and on_start doesn't swallow it.
        let later = t(2026, 12, 18, 10, 0);
        assert_eq!(due_at(&on_start(&s, later), later), Some(moment));
        // Claimed on time or late, it has run: no next run, nothing due.
        for now in [moment + 20_000, later] {
            let claimed = claim(&s, moment, now);
            assert_eq!((next_run(&claimed), due_at(&claimed, later + 1_000_000)), (None, None));
        }
        assert_eq!(due_at(&Schedule { enabled: false, ..s }, later), None);
    }

    #[test]
    fn a_once_schedule_that_started_at_its_moment_is_finished_and_one_that_failed_is_not() {
        zagreb();
        let moment = t(2026, 12, 16, 9, 0);
        let run = |at: i64, ok: bool, error: Option<&str>| Some(Run { at, pane_id: None, ok, error: error.map(str::to_owned) });
        let s = make(once("2026-12-16", "09:00"), t(2026, 11, 18, 12, 0));
        assert!(!finished(&s), "not run yet");
        assert!(finished(&Schedule { last_run: run(moment + 5_000, true, None), ..s.clone() }));
        assert!(!finished(&Schedule { last_run: run(moment + 5_000, false, Some("The project is no longer in Wings.")), ..s.clone() }), "failed: stays to show why");
        assert!(!finished(&Schedule { last_run: run(moment + 5_000, true, Some("Chat didn't open, so it ran in a terminal.")), ..s.clone() }), "a note stays");
        // Run now before its date: it still runs on its date.
        assert!(!finished(&Schedule { last_run: run(moment - HOUR, true, None), ..s.clone() }));
        assert!(!finished(&Schedule { last_run: run(moment + 5_000, true, None), ..make(daily("09:00", &ALL), moment) }), "only a once schedule");
    }

    #[test]
    fn a_date_is_a_day_the_calendar_has_and_one_in_the_past_is_refused() {
        zagreb();
        assert_eq!(parse_date("2026-12-16"), Some((2026, 12, 16)));
        assert_eq!(parse_date("2028-02-29"), Some((2028, 2, 29)));
        assert!(["2026-02-30", "2026-13-01", "2026-00-10", "2026-12-00", "2026-1-16", "26-12-16", "2026/12/16", "2026-12-16 ", ""].iter().all(|d| parse_date(d).is_none()));
        let now = t(2026, 12, 16, 9, 0);
        assert!(refuse_past(&once("2026-12-16", "09:00"), now).unwrap_err().contains("passed"));
        assert!(refuse_past(&once("2026-12-16", "09:01"), now).is_ok());
        assert!(refuse_past(&once("2026-12-15", "23:59"), now).is_err());
        assert!(refuse_past(&daily("09:00", &ALL), now).is_ok());
        let draft = |when| Draft { name: String::new(), project_id: "p".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "Go".into(), when };
        assert!(clean_draft(&draft(once("2026-02-30", "09:00"))).unwrap_err().contains("YYYY-MM-DD"));
        assert_eq!(clean_draft(&draft(once("2026-12-16", "9:00"))).unwrap_err(), "Pick a time of day.");
        assert_eq!(clean_draft(&draft(once("2026-12-16", "09:00"))).unwrap().when, once("2026-12-16", "09:00"));
        assert_eq!(When::from_json(&once("2026-12-16", "09:00").to_json()), Some(once("2026-12-16", "09:00")));
        assert_eq!(describe_when(&once("2026-12-16", "09:00")), "Once, 16 Dec 2026 at 09:00");
        assert_eq!(describe_moment(t(2026, 12, 16, 9, 5)), "16 Dec 2026, 09:05");
        assert_eq!(describe_once_next(t(2026, 12, 16, 9, 0), t(2026, 12, 4, 12, 0)), "in 12 days");
        assert_eq!(describe_once_next(t(2027, 4, 16, 9, 0), t(2026, 12, 4, 12, 0)), "in 4 months");
        assert_eq!(describe_once_next(t(2099, 12, 16, 9, 0), t(2026, 12, 4, 12, 0)), "in 73 years");
    }

    #[test]
    fn a_prompt_is_one_line_that_cant_read_as_a_flag() {
        let terminal = |raw: &str| clean_prompt(raw, RunIn::Terminal);
        assert_eq!(terminal("  Fix the\n\n  build\tplease ").unwrap(), "Fix the build please");
        assert!(terminal("--resume").unwrap_err().contains("dash"));
        assert!(terminal(" \n ").unwrap_err().starts_with("Write what"));
        assert!(terminal(&"é".repeat(2001)).unwrap_err().contains("too long"));
    }

    #[test]
    fn a_chat_runs_prompt_keeps_its_lines_and_may_be_twenty_thousand_characters() {
        let chat = |raw: &str| clean_prompt(raw, RunIn::Chat);
        // No shell reads it: line breaks stay, and a dash is only a dash.
        assert_eq!(chat("  Fix the build:\r\n\n- tests\n- lint \n").unwrap(), "Fix the build:\n\n- tests\n- lint");
        assert_eq!(chat("--resume the work").unwrap(), "--resume the work");
        assert!(chat(" \n ").unwrap_err().starts_with("Write what"));
        assert_eq!(chat(&"é".repeat(MAX_CHAT_PROMPT_CHARS)).unwrap().chars().count(), MAX_CHAT_PROMPT_CHARS);
        assert!(chat(&"é".repeat(MAX_CHAT_PROMPT_CHARS + 1)).unwrap_err().contains("20,000"));
        // The same prompt in a terminal is held to 4 KB, and a draft takes the limit of where it runs.
        assert!(clean_prompt(&"a".repeat(5000), RunIn::Terminal).unwrap_err().contains("4 KB"));
        let draft = |agent, run_in| Draft { name: String::new(), project_id: "p".into(), agent, run_in, wakes: None, prompt: "a".repeat(5000), when: When::Every { hours: 6 } };
        assert!(clean_draft(&draft(Agent::Claude, RunIn::Chat)).is_ok());
        assert!(clean_draft(&draft(Agent::Claude, RunIn::Terminal)).is_err());
        assert!(clean_draft(&draft(Agent::OpenCode, RunIn::Chat)).is_err(), "only Claude Code runs in the chat");
        // A title is one line.
        assert_eq!(name_of("", "Fix the build:\n\n- tests"), "Fix the build: - tests");
    }

    #[test]
    fn a_draft_keeps_the_picked_days_in_the_weeks_order_and_refuses_what_the_form_names() {
        let draft = |when| Draft { name: "  Review  ".into(), project_id: "p".into(), agent: Agent::Claude, run_in: RunIn::Terminal, wakes: None, prompt: "Go".into(), when };
        let cleaned = clean_draft(&draft(daily("09:00", &[0, 5, 1, 1, 9]))).unwrap();
        assert_eq!((cleaned.name.as_str(), cleaned.when), ("Review", daily("09:00", &[1, 5, 0])));
        assert_eq!(clean_draft(&draft(daily("9:00", &[1]))).unwrap_err(), "Pick a time of day.");
        assert_eq!(clean_draft(&draft(daily("09:00", &[]))).unwrap_err(), "Pick at least one day.");
        assert_eq!(clean_draft(&draft(When::Every { hours: 5 })).unwrap_err(), "Pick how many hours.");
        assert!(["00:00", "23:59", "19:30"].iter().all(|time| time_ok(time)) && ["24:00", "09:60", "9:00", "09-00"].iter().all(|time| !time_ok(time)));
        assert_eq!([describe_when(&daily("09:00", &[1, 2, 3, 4, 5])), describe_when(&daily("09:00", &[6, 0])), describe_when(&When::Every { hours: 1 })], ["Weekdays at 09:00", "Sat, Sun at 09:00", "Every hour"]);
    }

    #[test]
    fn where_a_run_opens_defaults_to_a_terminal_for_old_schedules_and_is_the_chat_for_claude_only() {
        // A schedule saved before the choice existed has no `runIn`.
        let old = json!({ "id": "a", "name": "", "projectId": "p", "agent": "claude", "prompt": "Go", "when": { "kind": "every", "hours": 1 }, "enabled": true, "anchor": 0 });
        let mut kept = old.clone();
        let loaded = Schedule::from_json(&old).unwrap();
        assert_eq!(loaded.run_in, RunIn::Terminal);
        // A terminal schedule is saved as it always was.
        assert_eq!(loaded.to_json().get("runIn"), None);
        kept["runIn"] = "chat".into();
        let chat = Schedule::from_json(&kept).unwrap();
        assert_eq!(chat.run_in, RunIn::Chat);
        assert_eq!(Schedule::from_json(&chat.to_json()).unwrap().run_in, RunIn::Chat);
        assert_eq!(Draft::from_json(&chat.draft().to_json()).unwrap().run_in, RunIn::Chat);
        assert_eq!(Schedule::from_json(&json!({ "id": "a", "agent": "claude", "runIn": "x", "when": old["when"], "anchor": 0 })).unwrap().run_in, RunIn::Terminal);
        // Saving keeps the chat for Claude and turns it into a terminal for another agent.
        let draft = |agent| Draft { name: String::new(), project_id: "p".into(), agent, run_in: RunIn::Chat, wakes: None, prompt: "Go".into(), when: When::Every { hours: 1 } };
        assert_eq!(clean_draft(&draft(Agent::Claude)).unwrap().run_in, RunIn::Chat);
        assert_eq!(clean_draft(&draft(Agent::OpenCode)).unwrap().run_in, RunIn::Terminal);
    }

    #[test]
    fn next_run_reads_as_a_wait_then_as_a_day_and_time() {
        zagreb();
        let now = t(2026, 5, 4, 10, 0);
        assert_eq!(describe_next(now + 25 * 60_000, now), "in 25 min");
        assert_eq!(describe_next(now + 3 * HOUR, now), "in 3 h");
        assert_eq!(describe_next(t(2026, 5, 4, 22, 0), now), "Today 22:00");
        assert_eq!(describe_next(t(2026, 5, 5, 9, 0), now), "Tomorrow 09:00");
        assert_eq!(describe_next(t(2026, 5, 11, 9, 0), now), "Mon 09:00");
    }
}

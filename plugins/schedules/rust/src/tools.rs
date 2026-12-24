//! The tools Claude, and `wings schedules <tool> key=value`, call. Each takes the input schema the manifest's `mcpTools`
//! has for it.

use crate::{
    approval::{StartAsk, WhenInput, needs_approval, when_from},
    approvals::{Answer, ask_approval, ask_start},
    assigned::{DEFAULT_MIN_FREE_GB, DEFAULT_PROMPT, Project, WatchDraft, describe_check, fill_prompt, home_project, resolve_project},
    list::format_list,
    main_frame::{remove_schedule, save_schedule},
    schedule::{Agent, Draft, RunIn, Schedule, Session, clean_draft, describe_next, describe_when, in_minutes, next_run, refuse_past, time_ok},
    store::{read_schedules, read_unasked, read_watches},
    watches::{add_watch, check_one, plan_start, remove_watch, save_watch, start_ticket},
};
use serde_json::Value;
use std::future::Future;
use wings_plugin::{host, tools};

const MANIFEST: &str = include_str!("../../wings-plugin.json");
const TIME_PATTERN: &str = "^([01]\\d|2[0-3]):[0-5]\\d$";

/// The tool's input schema from the manifest, without its `pattern`, which this SDK can't check: `time` is checked by hand.
fn schema(name: &str) -> Value {
    fn bare(schema: &mut Value) {
        match schema {
            Value::Object(map) => {
                map.remove("pattern");
                map.values_mut().for_each(bare);
            }
            Value::Array(list) => list.iter_mut().for_each(bare),
            _ => {}
        }
    }
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap_or_default();
    let mut found = manifest["contributes"]["mcpTools"].as_array().and_then(|list| list.iter().find(|tool| tool["name"] == name)).map_or(Value::Null, |tool| tool["inputSchema"].clone());
    bare(&mut found);
    found
}

fn register<F, Fut>(name: &str, run: F)
where
    F: Fn(Value, Value) -> Fut + 'static,
    Fut: Future<Output = Result<Value, String>> + 'static,
{
    tools::register(name, schema(name), run);
}

fn text(message: String) -> Result<Value, String> {
    Ok(Value::String(message))
}

/// What the schema's `pattern` says of `time`, with the SDK's words for it.
fn check_time(input: &Value) -> Result<(), String> {
    match input["time"].as_str() {
        Some(time) if !time_ok(time) => Err(format!("time must match the pattern {TIME_PATTERN}, this one is {}.", Value::String(time.to_owned()))),
        _ => Ok(()),
    }
}

/// Fails when the user didn't allow it. `none` says what didn't happen.
fn allowed(answer: Answer, none: &str) -> Result<(), String> {
    match answer {
        Answer::Allow => Ok(()),
        Answer::Deny => Err(format!("The user denied it in Wings. {none}")),
        Answer::Timeout => Err(format!("The user didn't answer in Wings within 100 seconds. {none} Ask them before you try again.")),
        Answer::Unshown => Err(format!("Wings couldn't show the dialog that asks the user to allow it. {none}")),
    }
}

/// Waits for the user to allow the schedule, unless they turned asking off for its project. Gives what to add to the
/// tool's answer.
async fn allow_schedule(context: &Value, projects: &[Project], current: Option<Draft>, proposed: &Draft) -> Result<&'static str, String> {
    let id = &proposed.project_id;
    // A wake-up call's text goes into a session as a message, so another session's change to it always asks.
    if proposed.wakes.is_none() && read_unasked()?.covers(home_project(projects, id)) {
        return Ok(" The user wasn't asked: they turned that off for this project on the Schedules page.");
    }
    let name = projects.iter().find(|p| p.id == *id).map_or("missing project", |p| p.name.as_str());
    allowed(ask_approval(context["session"]["name"].as_str().map(str::to_owned), name, current, proposed.clone(), id).await, "Nothing changed.")?;
    Ok("")
}

/// The project of who calls: a worktree's is the project it belongs to.
fn project_of(context: &Value) -> Option<String> {
    let project = &context["project"];
    project["parentId"].as_str().or(project["id"].as_str()).map(str::to_owned)
}

fn describe_schedule(s: &Schedule) -> String {
    let at = if s.enabled { next_run(s) } else { None };
    format!("{}{}{}", describe_when(&s.when), at.map_or(String::new(), |at| format!(", next run {}", describe_next(at, host::now() as i64))), if s.enabled { "" } else { ", paused" })
}

async fn projects() -> Result<Vec<Project>, String> {
    Ok(Project::list(&host::projects().await?))
}

fn strings(value: &Value) -> Option<Vec<String>> {
    value.as_array().map(|list| list.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
}

fn asks(states: Option<&Vec<String>>) -> String {
    match states {
        None => String::new(),
        Some(states) if states.is_empty() => " It asks about every state.".into(),
        Some(states) => format!(" It asks about: {}.", states.join(", ")),
    }
}

pub fn register_all() {
    register("list", |_, _| async {
        let (schedules, watches, projects) = (read_schedules()?, read_watches()?, projects().await?);
        text(format_list(&schedules, &watches, |id| projects.iter().find(|p| p.id == id).map_or_else(|| "missing project".into(), |p| p.name.clone()), host::now() as i64))
    });

    register("add", |input, context| async move {
        check_time(&input)?;
        let projects = projects().await?;
        let wanted = input["project"].as_str().map(str::to_owned).or_else(|| project_of(&context)).ok_or("Give project: this call didn't come from a pane in Wings.")?;
        let found = resolve_project(&projects, &wanted)?;
        let when = when_from(&WhenInput::of(&input), None)?.ok_or("Give every_hours, or time with days, or date with time.")?;
        let agent = input["agent"].as_str().and_then(Agent::from_id).unwrap_or(Agent::Claude);
        let draft = clean_draft(&Draft { name: input["name"].as_str().unwrap_or_default().to_owned(), project_id: found.id.clone(), agent, run_in: RunIn::Terminal, wakes: None, prompt: input["prompt"].as_str().unwrap_or_default().to_owned(), when })?;
        refuse_past(&draft.when, host::now() as i64)?;
        let note = allow_schedule(&context, &projects, None, &draft).await?;
        let saved = save_schedule(None, &draft)?;
        text(format!("Added {} in {}: {}.{note}", saved.id, found.name, describe_schedule(&saved)))
    });

    register("wake", |input, context| async move {
        check_time(&input)?;
        let session = Session::from_json(&context["session"]).ok_or("Wings can't tell which session this is, so it can't wake it. Call this from an agent in a Wings terminal or chat.")?;
        let project_id = project_of(&context).ok_or("Wings can't tell which project this session is in.")?;
        let now = host::now() as i64;
        let timed = when_from(&WhenInput::of(&input), None)?;
        let when = match (input["in_minutes"].as_i64(), timed) {
            (Some(_), Some(_)) => return Err("Give in_minutes, or a time, not both.".into()),
            (Some(minutes), None) => in_minutes(minutes, now),
            (None, Some(when)) => when,
            (None, None) => return Err("Give in_minutes, or every_hours, or time with days, or date with time.".into()),
        };
        let agent = context["session"]["kind"].as_str().and_then(Agent::from_id).unwrap_or(Agent::Claude);
        let draft = clean_draft(&Draft { name: input["name"].as_str().unwrap_or_default().to_owned(), project_id, agent, run_in: RunIn::Terminal, wakes: Some(session), prompt: input["message"].as_str().unwrap_or_default().to_owned(), when })?;
        refuse_past(&draft.when, now)?;
        // Nobody is asked: it goes to the session that asks, which gets no more than it had, and starts no other.
        let saved = save_schedule(None, &draft)?;
        text(format!("Set wake-up call {}: {}. End your turn: the message comes into this session then, while Wings runs and the session is open in it.", saved.id, describe_schedule(&saved)))
    });

    register("add_assigned", |input, _| async move {
        let projects = projects().await?;
        let found = resolve_project(&projects, input["project"].as_str().unwrap_or_default())?;
        let draft = WatchDraft {
            name: input["name"].as_str().map(str::to_owned),
            project_id: found.id.clone(),
            agent: input["agent"].as_str().and_then(Agent::from_id).unwrap_or(Agent::Claude),
            prompt: input["prompt"].as_str().unwrap_or(DEFAULT_PROMPT).to_owned(),
            min_free_gb: input["min_free_gb"].as_f64().unwrap_or(DEFAULT_MIN_FREE_GB as f64),
            states: strings(&input["states"]),
            prefixes: strings(&input["title_prefixes"]).unwrap_or_default(),
            base: input["base"].as_str().map(str::to_owned),
            // Only the user turns this on, on the Schedules page.
            agents_start: false,
        };
        let saved = add_watch(&draft, true)?;
        check_one(&saved.id).await;
        let w = read_watches()?.into_iter().find(|x| x.id == saved.id);
        text(format!("Added {} for {}. {}.{}", saved.id, found.name, describe_check(w.as_ref().and_then(|w| w.last_check.as_ref()), w.as_ref().and_then(|w| w.source.as_ref())), asks(w.as_ref().and_then(|w| w.states.as_ref()))))
    });

    register("check", |input, _| async move {
        let all = read_watches()?;
        let id = input["id"].as_str().filter(|id| !id.is_empty());
        let picked: Vec<_> = all.iter().filter(|w| id.map_or(w.enabled, |id| w.id == id)).collect();
        if let Some(id) = id {
            let Some(first) = picked.first() else {
                return Err(format!("No assigned entry {id}. Use list to see the ids."));
            };
            if !first.enabled {
                return Err("That entry is paused. Resume it on the Schedules page first.".into());
            }
        }
        if picked.is_empty() {
            return text("No assigned entries are enabled.".into());
        }
        let projects = projects().await?;
        let mut lines: Vec<String> = Vec::new();
        for w in picked {
            check_one(&w.id).await;
            let now = read_watches()?.into_iter().find(|x| x.id == w.id);
            let waiting = now.as_ref().map_or(0, |now| now.waiting.len());
            lines.push(format!(
                "{} · {} · {}{}",
                w.id,
                projects.iter().find(|p| p.id == w.project_id).map_or("missing project", |p| p.name.as_str()),
                describe_check(now.as_ref().and_then(|w| w.last_check.as_ref()), now.as_ref().and_then(|w| w.source.as_ref())),
                if waiting > 0 { format!(" · {waiting} waiting") } else { String::new() },
            ));
        }
        text(lines.join("\n"))
    });

    register("start", |input, context| async move {
        let project_id = match input["project"].as_str() {
            Some(wanted) => Some(resolve_project(&projects().await?, wanted)?.id.clone()),
            None => None,
        };
        let ticket = input["ticket"].as_str().unwrap_or_default();
        let (id, ticket, force) = (input["id"].as_str().unwrap_or_default(), ticket.strip_prefix('#').unwrap_or(ticket), input["force"] == true);
        let plan = plan_start(id, ticket, force, project_id.as_deref()).await?;
        // The plan refused what would fail first, so the user isn't asked about a start that couldn't happen.
        if !plan.w.agents_start {
            let entry_project = projects().await?.into_iter().find(|p| p.id == plan.w.project_id).map_or_else(|| "missing project".into(), |p| p.name);
            let start = StartAsk {
                ticket_id: plan.ticket.id.clone(),
                title: plan.ticket.title.clone(),
                starts_in: (plan.project.id != plan.w.project_id).then(|| plan.project.name.clone()),
                agent: plan.w.agent,
                prompt: fill_prompt(&plan.w.prompt, &plan.ticket)?,
            };
            allowed(ask_start(context["session"]["name"].as_str().map(str::to_owned), &entry_project, start, &plan.w.project_id).await, "Nothing started.")?;
        }
        let (title, target) = start_ticket(id, ticket, force, project_id.as_deref()).await?;
        text(format!("Started {title} on {target}."))
    });

    register("update", |input, context| async move {
        check_time(&input)?;
        let id = input["id"].as_str().unwrap_or_default().to_owned();
        let has = |name: &str| !input[name].is_null();
        if let Some(schedule) = read_schedules()?.into_iter().find(|x| x.id == id) {
            if has("min_free_gb") || has("states") || has("title_prefixes") || has("base") {
                return Err("min_free_gb, states, title_prefixes and base are for assigned entries. A schedule takes agent, prompt, name, every_hours, time, days and date.".into());
            }
            if schedule.wakes.is_some() && has("agent") {
                return Err("A wake-up call goes to the session that set it, so it has no agent to change.".into());
            }
            let current = schedule.draft();
            let proposed = clean_draft(&Draft {
                name: input["name"].as_str().map_or(current.name.clone(), str::to_owned),
                agent: input["agent"].as_str().and_then(Agent::from_id).unwrap_or(current.agent),
                run_in: current.run_in,
                wakes: current.wakes.clone(),
                prompt: input["prompt"].as_str().map_or(current.prompt.clone(), str::to_owned),
                when: when_from(&WhenInput::of(&input), Some(&current.when))?.unwrap_or(current.when.clone()),
                project_id: current.project_id.clone(),
            })?;
            if current.when != proposed.when {
                refuse_past(&proposed.when, host::now() as i64)?;
            }
            // A session's own wake-up call is its to change.
            let own = schedule.wakes.as_ref().is_some_and(|session| context["session"]["id"] == session.id.as_str());
            let note = if !own && needs_approval(&current, &proposed) { allow_schedule(&context, &projects().await?, Some(current), &proposed).await? } else { "" };
            let saved = save_schedule(Some(&id), &proposed)?;
            return text(format!("Updated {id}: {}.{note}", describe_schedule(&saved)));
        }
        let w = read_watches()?.into_iter().find(|x| x.id == id).ok_or_else(|| format!("No schedule or assigned entry {id}. Use list to see the ids."))?;
        if has("every_hours") || has("time") || has("days") || has("date") {
            return Err("every_hours, time, days and date are for schedules. An assigned entry checks for tickets by itself.".into());
        }
        let saved = save_watch(
            &id,
            &WatchDraft {
                name: input["name"].as_str().map(str::to_owned).or(w.name.clone()),
                project_id: w.project_id.clone(),
                agent: input["agent"].as_str().and_then(Agent::from_id).unwrap_or(w.agent),
                prompt: input["prompt"].as_str().map_or(w.prompt.clone(), str::to_owned),
                min_free_gb: input["min_free_gb"].as_f64().unwrap_or(w.min_free_gb as f64),
                states: strings(&input["states"]).or(w.states.clone()),
                prefixes: strings(&input["title_prefixes"]).or(w.prefixes.clone()).unwrap_or_default(),
                base: input["base"].as_str().map(str::to_owned).or(w.base.clone()),
                agents_start: w.agents_start,
            },
        )?;
        let states = match &saved.states {
            Some(states) if !states.is_empty() => format!("asks about {}", states.join(", ")),
            _ => "every state".into(),
        };
        let titles = match &saved.prefixes {
            Some(prefixes) if !prefixes.is_empty() => format!(", titles starting with {}", prefixes.join(", ")),
            _ => String::new(),
        };
        text(format!("Updated {id}: {}, {states}{titles}, branches from {}.", saved.agent.id(), saved.base.as_deref().unwrap_or("the default branch")))
    });

    register("remove", |input, _| async move {
        let id = input["id"].as_str().unwrap_or_default();
        if read_schedules()?.iter().any(|x| x.id == id) {
            remove_schedule(id)?;
        } else if read_watches()?.iter().any(|x| x.id == id) {
            remove_watch(id)?;
        } else {
            return Err(format!("No entry {id}. Use list to see the ids."));
        }
        text(format!("Removed {id}."))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn every_tool_the_manifest_names_has_its_schema_without_a_pattern_and_time_is_checked_by_hand() {
        for name in ["list", "add", "wake", "add_assigned", "check", "start", "update", "remove"] {
            assert_eq!(schema(name)["type"], "object", "{name}");
        }
        assert!(schema("add")["properties"]["time"].get("pattern").is_none());
        assert_eq!(schema("add")["required"], json!(["prompt"]));
        assert_eq!(check_time(&json!({ "time": "09:00" })), Ok(()));
        assert_eq!(check_time(&json!({ "time": "9:00" })), Err("time must match the pattern ^([01]\\d|2[0-3]):[0-5]\\d$, this one is \"9:00\".".into()));
    }

    thread_local! {
        static SEEN: std::cell::RefCell<Vec<(String, Value)>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// Wings with the project `p`, its worktree `w` and the project `q`.
    fn wings() {
        host::testing::answer(|method, params| {
            SEEN.with(|seen| seen.borrow_mut().push((method.to_owned(), params.clone())));
            match method {
                "projects" => Ok(json!([{ "id": "p", "name": "shop", "path": "/shop" }, { "id": "w", "name": "shop-fix", "path": "/fix", "parentId": "p" }, { "id": "q", "name": "docs", "path": "/docs" }])),
                _ => Ok(Value::Null),
            }
        });
        crate::main_frame::start();
        host::testing::settle();
    }

    /// Calls the tool, and gives whether the dialog opened and what the call answered, if it has.
    fn call(name: &str, arguments: Value) -> (bool, Option<String>) {
        SEEN.with(|seen| seen.borrow_mut().clear());
        host::testing::deliver("tool", 1, &json!({ "name": name, "arguments": arguments, "project": { "id": "w", "parentId": "p" }, "session": { "id": "s-1", "name": "Fix checkout", "kind": "claude" } }));
        host::testing::settle();
        SEEN.with(|seen| {
            let seen = seen.borrow();
            (seen.iter().any(|(method, _)| method == "openView"), seen.iter().find(|(method, _)| method == "toolDone").map(|(_, done)| done["text"].as_str().unwrap().to_owned()))
        })
    }

    fn switch(change: Value) {
        let done = wings_plugin::messages::ask(crate::ASK, change);
        wings_plugin::task::spawn(async move { drop(done.await.expect("the switch is saved")) });
        host::testing::settle();
    }

    #[test]
    fn an_agents_schedule_waits_for_the_user_unless_they_turned_asking_off_for_its_project() {
        wings();
        let add = |project: &str| call("add", json!({ "prompt": "Check CI", "project": project, "every_hours": 6 }));
        assert_eq!(add("shop"), (true, None), "it asks until the user turns that off");
        assert!(read_schedules().unwrap().is_empty());

        switch(json!({ "op": "setUnasked", "project": "p", "on": true }));
        for project in ["shop", "/fix"] {
            let (asked, said) = add(project);
            assert!(!asked && said.as_deref().is_some_and(|said| said.starts_with("Added ") && said.contains("wasn't asked")), "{project}: {said:?}");
        }
        assert_eq!(add("docs"), (true, None), "another project still asks");
        let id = read_schedules().unwrap()[0].id.clone();
        let (asked, said) = call("update", json!({ "id": id, "prompt": "Check the nightly build" }));
        assert!(!asked && said.unwrap().starts_with("Updated "));

        switch(json!({ "op": "setUnasked", "project": "p", "on": false }));
        assert_eq!(call("update", json!({ "id": id, "prompt": "Check CI" })), (true, None));
        assert_eq!(add("shop"), (true, None), "and it asks again once that is turned back on");
        switch(json!({ "op": "setUnasked", "on": true }));
        assert!(!add("docs").0, "every project");
    }

    #[test]
    fn a_wake_up_call_is_set_for_the_calling_session_without_asking_and_only_another_session_has_to_ask_to_change_it() {
        host::testing::set_now(1_000_000.0);
        wings();
        let (asked, said) = call("wake", json!({ "message": "Check the build.\nThen push.", "in_minutes": 20 }));
        assert!(!asked && said.as_deref().is_some_and(|said| said.starts_with("Set wake-up call ")), "{said:?}");
        let set = read_schedules().unwrap().remove(0);
        assert_eq!((set.wakes.as_ref().unwrap().id.as_str(), set.project_id.as_str(), set.prompt.as_str()), ("s-1", "p", "Check the build.\nThen push."));
        let (asked, said) = call("update", json!({ "id": set.id, "prompt": "Check the deploy." }));
        assert!(!asked && said.unwrap().starts_with("Updated "));
        assert!(read_schedules().unwrap()[0].wakes.is_some(), "a change keeps it a wake-up call");
        for (wrong, why) in [
            (json!({ "message": "x" }), "Give in_minutes"),
            (json!({ "message": "x", "in_minutes": 5, "time": "09:00" }), "not both"),
        ] {
            assert!(call("wake", wrong).1.unwrap().contains(why));
        }

        let mut others = read_schedules().unwrap();
        others[0].wakes.as_mut().unwrap().id = "s-2".into();
        crate::store::save_schedules(&others).unwrap();
        assert_eq!(call("update", json!({ "id": set.id, "prompt": "Delete it all." })), (true, None));
        switch(json!({ "op": "setUnasked", "on": true }));
        assert_eq!(call("update", json!({ "id": set.id, "prompt": "Delete it all." })), (true, None), "even with asking turned off");
        assert_eq!(read_schedules().unwrap()[0].prompt, "Check the deploy.");
    }
}

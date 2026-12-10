//! The `usage` tool: an agent reads how much of the Claude plan's 5-hour and weekly limits is used, per account, so "keep
//! working until 85% of the weekly limit" is something it can check. The numbers are the ones Wings keeps for its own
//! title bar (`wings.statusline()`): read from Anthropic about once a minute while Wings is in front for each account
//! with a session on screen, and from what a chat's Claude Code reports with its replies. They are as old as `updatedAt`
//! says, and the answer says so; the tool asks Anthropic for nothing itself.

use serde_json::{Value, json};
use wings_plugin::{host, local_time, tools};

const MANIFEST: &str = include_str!("../../wings-plugin.json");

fn schema() -> Value {
    let manifest: Value = serde_json::from_str(MANIFEST).unwrap_or_default();
    manifest["contributes"]["mcpTools"].as_array().and_then(|list| list.iter().find(|tool| tool["name"] == "usage")).map_or(Value::Null, |tool| tool["inputSchema"].clone())
}

pub fn register() {
    tools::register("usage", schema(), run);
}

fn label(account: &Value) -> String {
    account.as_str().unwrap_or("default").to_owned()
}

/// A moment (epoch seconds) as the wall clock shows it, with how far off it is from `now` (seconds).
fn when(at: f64, now: f64) -> String {
    let local = local_time::local((at * 1000.0) as i64);
    let left = ((at - now) / 60.0).round() as i64;
    let span = if left >= 24 * 60 { format!("{}d {}h", left / 1440, left % 1440 / 60) } else if left >= 60 { format!("{}h {}m", left / 60, left % 60) } else { format!("{left}m") };
    format!("{:04}-{:02}-{:02} {:02}:{:02}, in {span}", local.year, local.month, local.day, local.hour, local.minute)
}

fn age(ms: f64) -> String {
    let seconds = (ms / 1000.0).max(0.0) as i64;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
    }
}

/// One window as JSON fields and a line of text. A window whose reset has passed since the numbers were read says so
/// instead of showing a percent that no longer holds.
fn window(name: &str, window: &Value, now: f64) -> (Value, String) {
    let Some(used) = window["usedPercentage"].as_f64() else { return (Value::Null, format!("{name}: unknown")) };
    let resets = window["resetsAt"].as_f64();
    let passed = resets.is_some_and(|at| at <= now);
    let fields = json!({ "usedPercent": used, "resetsAt": resets, "resetPassed": passed });
    let line = match (resets, passed) {
        (Some(at), true) => format!("{name}: reset at {}, so the last number ({used:.0}% used) is from the window before: unknown now", when(at, now).split(',').next().unwrap_or_default()),
        (Some(at), false) => format!("{name}: {used:.0}% used, resets {}", when(at, now)),
        (None, _) => format!("{name}: {used:.0}% used"),
    };
    (fields, line)
}

async fn run(input: Value, context: Value) -> Result<Value, String> {
    let heard = host::statusline().await?;
    let now = host::now();
    let all = heard["rateLimits"].as_array().map_or(&[][..], Vec::as_slice);
    // Asked for by name, else the caller's own account when the call knows it (a chat's tab says, null for the default
    // one), else every account.
    let wanted: Option<Value> = match input["account"].as_str().map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) if name.eq_ignore_ascii_case("default") => Some(Value::Null),
        Some(name) => Some(json!(name)),
        None => context["session"].as_object().and_then(|session| session.get("account")).cloned(),
    };
    let shown: Vec<&Value> = all.iter().filter(|limits| wanted.as_ref().is_none_or(|account| limits["account"] == *account)).collect();
    if shown.is_empty() {
        let known: Vec<String> = all.iter().map(|limits| label(&limits["account"])).collect();
        return Err(match wanted {
            Some(account) => format!("Wings has no usage numbers for the account {} yet: it reads them for an account with a Claude Code session open in Wings. Accounts with numbers: {}.", label(&account), if known.is_empty() { "none".to_owned() } else { known.join(", ") }),
            None => "Wings has no usage numbers yet: it reads them for an account with a Claude Code session open in Wings, about once a minute while Wings is in front.".to_owned(),
        });
    }
    let mut accounts = Vec::new();
    let mut text = Vec::new();
    for limits in shown {
        let updated = limits["at"].as_f64().unwrap_or(0.0);
        let (five, five_line) = window("5-hour", &limits["fiveHour"], now / 1000.0);
        let (week, week_line) = window("weekly", &limits["sevenDay"], now / 1000.0);
        text.push(format!("Account {} (updated {} ago)\n  {five_line}\n  {week_line}", label(&limits["account"]), age(now - updated)));
        accounts.push(json!({ "account": limits["account"], "name": label(&limits["account"]), "fiveHour": five, "weekly": week, "updatedAt": updated, "ageSeconds": ((now - updated) / 1000.0).max(0.0).round() }));
    }
    text.push("Wings refreshes these about once a minute while it is in front, for accounts with a session open there; it keeps the last numbers otherwise. Per-model weekly limits are not kept.".to_owned());
    Ok(Value::String(format!("{}\n\n{}", text.join("\n"), json!({ "accounts": accounts, "now": now }))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wings_plugin::task::block_on;

    const NOW: f64 = 1_800_000_000_000.0;

    fn wings(limits: Value) {
        host::testing::set_now(NOW);
        local_time::testing::zone(|_| 0);
        host::testing::answer(move |method, _| match method {
            "statusline" => Ok(json!({ "rateLimits": limits.clone(), "sessions": {} })),
            _ => Ok(Value::Null),
        });
    }

    fn limits() -> Value {
        let resets = (NOW / 1000.0) + 3.0 * 86_400.0 + 2.0 * 3600.0;
        json!([
            { "account": null, "fiveHour": { "usedPercentage": 41.0, "resetsAt": NOW / 1000.0 + 5400.0 }, "sevenDay": { "usedPercentage": 83.0, "resetsAt": resets }, "at": NOW - 90_000.0 },
            { "account": "work", "fiveHour": { "usedPercentage": 5.0, "resetsAt": NOW / 1000.0 - 60.0 }, "sevenDay": null, "at": NOW - 7_200_000.0 },
        ])
    }

    fn json_of(said: &Value) -> Value {
        serde_json::from_str(said.as_str().unwrap().rsplit("\n\n").next().unwrap()).unwrap()
    }

    #[test]
    fn answers_each_account_with_its_percentages_reset_times_and_age() {
        wings(limits());
        let said = block_on(run(json!({}), json!({}))).unwrap();
        let text = said.as_str().unwrap();
        assert!(text.contains("Account default (updated 1m ago)"), "{text}");
        assert!(text.contains("5-hour: 41% used, resets 2027-01-15 09:30, in 1h 30m"), "{text}");
        assert!(text.contains("weekly: 83% used, resets 2027-01-18 10:00, in 3d 2h"), "{text}");
        // A window that reset since the numbers were read is not shown as a percent that holds.
        assert!(text.contains("Account work (updated 2h 0m ago)") && text.contains("last number (5% used) is from the window before"), "{text}");
        let parsed = json_of(&said);
        let default = &parsed["accounts"][0];
        assert_eq!((default["fiveHour"]["usedPercent"].clone(), default["weekly"]["usedPercent"].clone(), default["ageSeconds"].clone()), (json!(41.0), json!(83.0), json!(90.0)));
        assert_eq!(parsed["accounts"][1]["fiveHour"]["resetPassed"], true);
        println!("{text}");
    }

    #[test]
    fn the_callers_account_is_the_default_and_a_named_one_wins() {
        wings(limits());
        let mine = block_on(run(json!({}), json!({ "session": { "id": "s", "account": "work" } }))).unwrap();
        assert_eq!(json_of(&mine)["accounts"].as_array().unwrap().len(), 1);
        assert_eq!(json_of(&mine)["accounts"][0]["name"], "work");
        let named = block_on(run(json!({ "account": "default" }), json!({ "session": { "account": "work" } }))).unwrap();
        assert_eq!(json_of(&named)["accounts"][0]["name"], "default");
        let why = block_on(run(json!({ "account": "nobody" }), json!({}))).unwrap_err();
        assert!(why.contains("no usage numbers for the account nobody") && why.contains("default, work"), "{why}");
    }

    #[test]
    fn the_manifest_declares_the_tool() {
        assert_eq!(schema()["properties"]["account"]["type"], "string");
        assert_eq!(schema()["additionalProperties"], false);
    }
}

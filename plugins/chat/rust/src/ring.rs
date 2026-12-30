//! The header's account button: the account's mark inside concentric rings, outside in this chat's context, the next 5 hours
//! and the week, each filling with how much is used and coloured as its bar in the popover is (the rings need Wings 0.2.187:
//! a shape's own tone). The popover under it has the accounts (the one in use ticked, a click starts a chat under another)
//! and the three limits.
//!
//! The popover is the page's floating split (`view::chat_page` puts the page in `floating`), which the app draws as a card
//! over the page's right side under the header and closes on Escape or a press outside it: no node opens a rich popover
//! from a button, and `Menu` holds only text rows.

use std::f64::consts::{PI, TAU};

use serde_json::json;
use wings_plugin::{
    format::clock,
    host,
    local_time::local,
    pace,
    ui::{Node, button, card, gauge, icon, icons, list_button, muted, row, stack, text},
};

use crate::{
    chat::{self, Chat},
    usage::Panel,
    usage_view::{self, Boost},
};

/// The popover's width, and the floating split's: the card's 300 points and the 12 the app leaves round it.
const WIDTH: u32 = 300;
const FRAME: u32 = WIDTH + 24;
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Lucide's `circle-user-round`, for an account with no mark of its own.
const ACCOUNT: [&str; 3] = ["M18 20a6 6 0 0 0-12 0", "M8 10a4 4 0 1 0 8 0a4 4 0 1 0-8 0", "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0"];

/// How full this chat's context is, from 0 to 100, once Claude Code has said it.
fn context(c: &Chat) -> Option<u64> {
    c.session.conversation.usage.context.map(|context| (context.used * 100 / context.window.max(1)).min(100))
}

/// The plan's limits as the chat shows them, from the conversation's usage: (label, percent used, when it resets in ms),
/// the five-hour window first.
pub fn limits_of(c: &Chat) -> Vec<(&str, u64, Option<f64>)> {
    let mut limits: Vec<_> = c.session.conversation.usage.limits.iter().map(|limit| (limit.label.as_str(), limit.used.round() as u64, limit.resets_at.map(|at| at as f64))).collect();
    limits.sort_by_key(|(label, ..)| *label != "5h");
    limits
}

/// The prompt cache's clock at `now` (ms): "Cache warm · 3m left" or "Cache expired", None before any request.
pub fn cache(c: &Chat, now: u64) -> Option<String> {
    c.session.conversation.usage.cache_until.map(|until| crate::spend::cache_line(until, now))
}

/// Whether the ring has anything to say: an account or a number.
fn has_content(c: &Chat) -> bool {
    // Another provider's chat has no Claude account or limits: only its context, when it says it.
    if c.provider.is_some() {
        return context(c).is_some();
    }
    !c.accounts.is_empty() || context(c).is_some() || !c.session.conversation.usage.limits.is_empty()
}

pub fn toggle() {
    // One floating card at a time: opening the usage popover closes the branch list. The card of where the chat works stays
    // open under it, and shows again once the popover closes.
    if crate::branch::is_listing() {
        crate::branch::close();
    }
    if chat::with(|c| {
        c.usage_open = !c.usage_open;
        c.usage_open
    }) {
        reload_accounts(chat::with(|c| c.run));
    }
}

/// Reads the accounts again as the popover or the usage dialog opens, in the chat's run `run`: a sign-in or sign-out in
/// Wings' settings, the Claude accounts plugin or a terminal tells an open chat nothing, and the list was only read
/// when the chat started. The account the chat runs under stays the one ticked, since signing in or out doesn't move
/// it; asking which it is again could copy its transcript.
pub fn reload_accounts(run: u32) {
    wings_plugin::task::spawn(async move {
        let Ok(mut accounts) = host::accounts().await else { return };
        chat::with(|c| {
            if c.run != run {
                return;
            }
            for account in &mut accounts {
                account.current = c.accounts.iter().any(|known| known.current && known.name == account.name);
            }
            c.accounts = accounts;
        });
    });
}

pub fn close() {
    chat::with(|c| c.usage_open = false);
}

/// The ring, as a header button lit while its popover is open. None until there is an account or a number to show.
pub fn trigger(c: &Chat, tight: bool) -> Option<Node> {
    if !has_content(c) {
        return None;
    }
    let rings = rings(c);
    // The prompt cache keeps what Claude has read, so the next message is cheaper and quicker while it is warm: counted down
    // from the last request by the host's clock, which the chat redraws for while Wings is in front.
    let cache = cache(c, host::now() as u64);
    let title = title(&rings, cache);
    let numbers = c.usage_in_ring.then(|| numbers(c, tight)).filter(|said| !said.is_empty());
    Some(
        Node::new("Button")
            .prop("variant", if c.usage_open { "secondary" } else { "ghost" })
            .prop("size", if numbers.is_some() { "sm" } else { "icon-sm" })
            .prop("label", "Account and limits")
            .prop("title", title)
            .on("onClick", |_| toggle())
            .child(face(&rings, c.provider.as_deref()))
            .maybe(numbers.map(|said| text(said).prop("size", "small").prop("weight", "medium")))
            .key("ring"),
    )
}

/// How a bar is toned at its limits: the level its `gauge` reaches, as the popover draws it.
fn level(percent: u64, (warn, danger): (u64, u64)) -> &'static str {
    match percent {
        p if p >= danger => "danger",
        p if p >= warn => "warn",
        _ => "info",
    }
}

/// The rings, outside in: this chat's context, the next 5 hours, the week, each with its name for the tooltip, how full it is
/// and its tone, as far as they are known. The tones are those of the popover's bars (`limits`).
fn rings(c: &Chat) -> Vec<(&'static str, u64, &'static str)> {
    let mut rings: Vec<(&'static str, u64, &'static str)> = context(c).map(|p| ("this chat", p, level(p, (70, 90)))).into_iter().collect();
    for want_five_hours in [true, false] {
        if let Some((_, used, _)) = limits_of(c).into_iter().find(|(label, ..)| (*label == "5h") == want_five_hours) {
            rings.push((if want_five_hours { "next 5 hours" } else { "this week" }, used, level(used, (80, 95))));
        }
    }
    rings
}

/// The button's tooltip: every ring's number, the warm cache, and what the button opens.
fn title(rings: &[(&str, u64, &str)], cache: Option<String>) -> String {
    let mut said = rings.iter().map(|(name, percent, _)| format!("{name} {percent}%")).collect::<Vec<_>>().join(" · ");
    if let Some(first) = said.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    match (said.is_empty(), cache) {
        (true, _) => "Your account and limits".to_owned(),
        (false, Some(warm)) => format!("{said} · {warm}. Your account and limits"),
        (false, None) => format!("{said}. Your account and limits"),
    }
}

/// The numbers beside the ring: this chat's context, then the 5-hour and weekly limits, as far as they are known. A tight
/// header keeps to the chat's percent.
fn numbers(c: &Chat, tight: bool) -> String {
    let mut parts: Vec<String> = context(c).map(|p| format!("{p}%")).into_iter().collect();
    if !tight {
        for (label, used, _) in limits_of(c) {
            parts.push(format!("{} {used}%", if label == "5h" { "5h" } else { "wk" }));
        }
    }
    parts.join(" · ")
}

/// A 26-point drawing: the account's mark (the agent's plugin icon) inside one ring for each of `rings` (outside in), each a faint track
/// with its percent drawn over it from 12 o'clock clockwise, in the ring's own tone (a shape's `tone`, Wings 0.2.187). With
/// none or one ring it is one ring round the mark on a faint well, drawn in that ring's tone (info with none, an empty
/// track), as the button always was. The shapes are fixed by the numbers: nothing in it moves.
fn face(rings: &[(&str, u64, &str)], provider: Option<&str>) -> Node {
    let mid = 14.0_f64;
    let arc = |ring: f64, percent: u64| {
        let angle = (percent as f64).clamp(0.0, 99.9) / 100.0 * TAU;
        let (x, y) = (mid + ring * angle.sin(), mid - ring * angle.cos());
        format!("M {mid} {} A {ring} {ring} 0 {} 1 {:.2} {:.2}", mid - ring, u8::from(angle > PI), x, y)
    };
    let many = rings.len() > 1;
    let mut shapes = Vec::new();
    // Three rings of 1.7 points a stroke, 2.7 apart (a gap of one point), leave room inside for a smaller mark.
    let (stroke, reach, ring_tone) = if many { (1.7, 4.0, "muted") } else { (2.2, 4.4, rings.first().map_or("info", |ring| ring.2)) };
    if many {
        for (at, (_, percent, tone)) in rings.iter().enumerate() {
            let ring = 12.9 - 2.7 * at as f64;
            shapes.push(json!(["circle", { "cx": mid, "cy": mid, "r": ring, "opacity": 0.22, "tone": tone }]));
            if *percent > 0 {
                shapes.push(json!(["path", { "d": arc(ring, *percent), "tone": tone }]));
            }
        }
    } else {
        let ring = 12.2;
        shapes.push(json!(["circle", { "cx": mid, "cy": mid, "r": ring, "opacity": 0.22 }]));
        shapes.push(json!(["circle", { "cx": mid, "cy": mid, "r": 9.4, "fill": "currentColor", "stroke": "none", "opacity": 0.1 }]));
        if let Some((_, percent @ 1.., _)) = rings.first() {
            shapes.push(json!(["path", { "d": arc(ring, *percent) }]));
        }
    }
    let face = Node::new("Svg")
        .prop("viewBox", "0 0 28 28")
        .prop("size", 26)
        .prop("tone", ring_tone)
        .prop("fill", "none")
        .prop("stroke", "currentColor")
        .prop("strokeWidth", stroke)
        .prop("strokeLinecap", "round")
        .prop("strokeLinejoin", "round")
        .prop("shapes", shapes);
    // The mark in the middle: the agent's own, in its colour, drawn by Wings over the rings (Wings 0.2.205). An agent Wings has
    // no mark for shows the rings alone.
    match crate::agents::icon_name(provider.unwrap_or(crate::link::PROVIDER)) {
        Some(name) => face.prop("mark", name).prop("markSize", (reach + 1.0) * 2.0 * 26.0 / 28.0),
        None => face,
    }
}

/// `main` with the popover floating over its right side while it is open.
pub fn floating(c: &Chat, main: Node) -> Node {
    let usage = c.usage_open && has_content(c);
    // The branch list floats here too, under the header, while the usage popover is shut.
    let branches = (!usage && !crate::pane::hides_card(c)).then(|| crate::branch::panel(c)).flatten();
    // The card of where the chat works stays open, as the Live pane it took the place of did, until its button closes it.
    let closes = usage || (branches.is_some() && crate::branch::is_listing());
    // It spans the page, so it also tells the chat when the page is too narrow for the header's words (`view::head_full`):
    // the header then keeps to icons and counts, where its buttons squeezed and drew over each other. Pinned, so the card
    // still opens in a narrow page.
    let split = Node::new("Split")
        .prop("defaultSize", FRAME)
        .prop("side", "end")
        .prop("float", true)
        .prop("pinned", true)
        .prop("collapseBelow", crate::view::head_full(c))
        // From here on the card fits beside a pane and the conversation. The split says so whether or not a pane is open, so
        // opening one knows at once.
        .prop("insetBelow", crate::pane::CHAT_LEAST + FRAME + crate::pane::beside_card(c).unwrap_or(crate::pane::NARROW))
        .on("onNarrow", |payload| chat::set_narrow(payload["narrow"].as_bool().unwrap_or(false), payload["inset"].as_bool().unwrap_or(false)));
    // The page is set in by the card's width only for a pane, which the card would hide: the conversation stays where it is
    // under it, as a column of one point always clears the card.
    let split = if crate::pane::beside_card(c).is_some() && crate::branch::is_open() { split } else { split.prop("insetColumn", 1) };
    // A press outside and Escape close it, so the handler is only there while it is open: it covers the page.
    let split = if closes { split.on("onClose", move |_| if usage { close() } else { crate::branch::close() }) } else { split };
    split.child(Node::new("Slot").prop("name", "start").child(main)).child(Node::new("Slot").prop("name", "end").children(if usage { Some(popover(c)) } else { branches }))
}

/// The card: the accounts, a divider, the three limits.
fn popover(c: &Chat) -> Node {
    let accounts: Vec<Node> = c
        .accounts
        .iter()
        .filter(|_| c.provider.is_none())
        .map(|account| {
            let label = account_label(account, &c.accounts);
            let value = account.name.clone().unwrap_or_else(|| chat::DEFAULT_ACCOUNT.to_owned());
            let current = account.current;
            let line = row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(icon(24, 2.0, &ACCOUNT).prop("size", 16))
                .child(text(label.as_str()).prop("size", "small").prop("truncate", true).prop("grow", true))
                .maybe(current.then(|| icon(24, 2.0, &icons::CHECK).prop("size", 14)));
            // The one in use changes nothing; another starts a chat under it, as the picker in the header did.
            list_button([line], move || {
                close();
                if !current {
                    chat::pick_account(&value);
                }
            })
            .prop("title", if current { "The account this chat runs under" } else { "Start a chat under this account" })
            .key(label)
        })
        .collect();
    let limits = limits(c);
    let divided = !accounts.is_empty() && !limits.is_empty();
    let limits = stack().prop("gap", "m").children(limits);
    let more = button("Where it goes", "ghost", false, || {
        close();
        chat::open_panel(Panel::Usage);
    })
    .prop("size", "sm")
    .prop("title", "What used the context and the limits")
    .key("ring-details");
    let body = stack()
        .prop("gap", "s")
        .maybe((!accounts.is_empty()).then(|| stack().prop("gap", "xs").children(accounts)))
        .child(if divided { Node::new("Bar").prop("edge", "top").child(limits) } else { limits })
        .child(
            row()
                .prop("gap", "s")
                .prop("align", "center")
                .child(text("Show numbers in the top row").prop("size", "small").prop("grow", true))
                .child(
                    wings_plugin::ui::checkbox("", c.usage_in_ring, |on| drop(crate::prefs::usage_in_ring().set(on)))
                        .prop("switch", true)
                        .aria_label("Show numbers in the top row")
                        .key("ring-numbers"),
                ),
        )
        .child(row().prop("justify", "end").child(more));
    card().prop("variant", "raised").child(body).key("ring-popover")
}

/// An account as the popover names it: by its email, else its name; two with one email say their name too.
fn account_label(account: &wings_plugin::host::AccountChoice, accounts: &[wings_plugin::host::AccountChoice]) -> String {
    let name = account.name.as_deref().unwrap_or("default");
    match &account.email {
        Some(email) if accounts.iter().filter(|other| other.email.as_ref() == Some(email)).count() > 1 => format!("{email} · {name}"),
        Some(email) => email.clone(),
        None => account.name.clone().unwrap_or_else(|| "Default account".to_owned()),
    }
}

/// A limit as a bar with its percent: this chat's context, then what Claude Code says of the 5 hours and the week.
fn limits(c: &Chat) -> Vec<Node> {
    let mut bars: Vec<Node> = Vec::new();
    if let Some(percent) = context(c) {
        bars.push(gauge("This chat", percent as f64, (70, 90), Some(format!("How much {} can keep in mind", crate::link::agent_name(c.provider.as_deref())))).key("limit-chat"));
    }
    let now = host::now();
    let promotion = usage_view::promotion(c, now);
    for (label, used, resets) in limits_of(c) {
        let (name, note) = match (label == "5h", resets) {
            (true, Some(ms)) => ("Next 5 hours", format!("Resets at {}", clock(ms))),
            (true, None) => ("Next 5 hours", "Resets in a few hours".to_owned()),
            (false, Some(ms)) => ("This week", format!("Resets {}", WEEKDAYS[local(ms as i64).weekday as usize % 7])),
            (false, None) => ("This week", "Resets once a week".to_owned()),
        };
        let boost = promotion.and_then(|promotion| Boost::of(promotion, label == "5h", resets));
        let note = match boost.as_ref().and_then(|boost| boost.line(used)) {
            Some(line) => format!("{note}. {line}"),
            None => note,
        };
        // Whether the rate so far runs the limit out before the reset, said after when it resets.
        let window = if label == "5h" { pace::FIVE_HOUR_MS } else { pace::SEVEN_DAY_MS };
        let note = match pace::pace(used as f64, resets, window, now).filter(|paced| paced.tone().is_some()) {
            Some(paced) => format!("{note}. {}", paced.say()),
            None => note,
        };
        let bar = gauge(name, used as f64, (80, 95), Some(note)).key(format!("limit-{label}"));
        bars.push(match boost {
            Some(boost) => boost.mark(bar),
            None => bar,
        });
    }
    if let Some(promotion) = promotion.filter(|_| !limits_of(c).is_empty()) {
        bars.push(muted(usage_view::until(promotion)).prop("size", "small").key("limits-promotion"));
    }
    if bars.is_empty() {
        bars.push(muted(format!("{} hasn't said how much is used yet.", if c.provider.is_some() { crate::link::agent_name(c.provider.as_deref()) } else { "Claude Code".to_owned() })).prop("size", "small").key("limits-wait"));
    }
    bars
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn(rings: &[(&str, u64, &str)]) -> serde_json::Value {
        wings_plugin::ui::tree_json(face(rings, None))
    }

    fn shapes(face: &serde_json::Value) -> Vec<serde_json::Value> {
        face["props"]["shapes"].as_array().unwrap().clone()
    }

    #[test]
    fn three_rings_have_a_track_and_an_arc_each_in_their_own_tone() {
        let face = drawn(&[("this chat", 92, "danger"), ("next 5 hours", 76, "info"), ("this week", 8, "info")]);
        let shapes = shapes(&face);
        let toned: Vec<(&str, &str)> = shapes.iter().filter_map(|s| Some((s[0].as_str()?, s[1]["tone"].as_str()?))).collect();
        assert_eq!(
            toned,
            [("circle", "danger"), ("path", "danger"), ("circle", "info"), ("path", "info"), ("circle", "info"), ("path", "info")]
        );
        assert!(shapes.len() <= 32);
        // The radii step inwards, the mark has no tone of its own and the drawing's is muted.
        let radii: Vec<f64> = shapes.iter().filter(|s| s[0] == "circle").map(|s| s[1]["r"].as_f64().unwrap()).collect();
        assert!(radii.windows(2).all(|pair| pair[0] > pair[1]), "{radii:?}");
        assert_eq!(face["props"]["tone"], "muted");
        assert!(shapes.iter().filter(|s| s[0] == "line").all(|s| s[1].get("tone").is_none()));
    }

    #[test]
    fn a_ring_with_nothing_used_has_only_its_track() {
        let shapes = shapes(&drawn(&[("this chat", 0, "info"), ("this week", 8, "info")]));
        assert_eq!(shapes.iter().filter(|s| s[0] == "path").count(), 1);
        assert_eq!(shapes.iter().filter(|s| s[0] == "circle").count(), 2);
    }

    #[test]
    fn with_no_limits_it_is_the_single_ring_it_always_was() {
        let face = drawn(&[("this chat", 92, "danger")]);
        assert_eq!(face["props"]["tone"], "danger");
        assert!(shapes(&face).iter().all(|s| s[1].get("tone").is_none()));
        assert_eq!(shapes(&face).iter().filter(|s| s[0] == "path").count(), 1);
        let none = drawn(&[]);
        assert_eq!(none["props"]["tone"], "info");
        assert_eq!(shapes(&none).iter().filter(|s| s[0] == "path").count(), 0);
    }

    #[test]
    fn the_rings_and_the_tooltip_follow_what_is_known_in_the_order_of_the_popover() {
        let (rings, said) = chat::with(|c| {
            // The week first: the rings still go 5 hours, then week.
            c.session.conversation.set_usage(Some((184_000, 200_000)), &[("7d", 8, None), ("5h", 85, None)]);
            let rings = rings(c);
            let said = title(&rings, Some("cache warm for 4m".into()));
            (rings, said)
        });
        assert_eq!(rings, [("this chat", 92, "danger"), ("next 5 hours", 85, "warn"), ("this week", 8, "info")]);
        assert_eq!(said, "This chat 92% · next 5 hours 85% · this week 8% · cache warm for 4m. Your account and limits");
        assert_eq!(title(&[], None), "Your account and limits");
        assert_eq!(title(&rings[1..2], None), "Next 5 hours 85%. Your account and limits");
    }

    #[test]
    fn opening_the_popover_shows_an_account_signed_in_since_the_chat_started() {
        use wings_plugin::host::AccountChoice;
        chat::with(|c| {
            c.usage_open = false;
            c.accounts = vec![AccountChoice { name: Some("work".into()), email: None, signed_in: false, current: true, promotion: None }];
        });
        // Signed in elsewhere since: Wings lists the account with its email, and another one beside it.
        host::testing::answer(|method, _| match method {
            "claudeAccountChoices" => Ok(serde_json::json!([
                { "name": null, "email": "me@home.example", "signedIn": true },
                { "name": "work", "email": "me@work.example", "signedIn": true },
            ])),
            _ => Ok(serde_json::Value::Null),
        });
        toggle();
        host::testing::settle();
        let accounts = chat::with(|c| c.accounts.clone());
        assert_eq!(
            accounts,
            [
                AccountChoice { name: None, email: Some("me@home.example".into()), signed_in: true, current: false, promotion: None },
                AccountChoice { name: Some("work".into()), email: Some("me@work.example".into()), signed_in: true, current: true, promotion: None },
            ]
        );
        let shown = wings_plugin::ui::tree_json(chat::with(|c| popover(c))).to_string();
        assert!(shown.contains("me@work.example") && shown.contains("me@home.example"), "{shown}");
    }
}

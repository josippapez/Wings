//! The header's account ring: the account's mark with a ring round it that fills with how much of Claude's context this chat
//! has used, and the popover under it with the accounts (the one in use ticked, a click starts a chat under another) and the
//! three limits: this chat's context, the next 5 hours and the week.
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
};

/// The popover's width, and the floating split's: the card's 300 points and the 12 the app leaves round it.
const WIDTH: u32 = 300;
const FRAME: u32 = WIDTH + 24;
const WEEKDAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

/// Lucide's `circle-user-round`, for an account with no mark of its own.
const ACCOUNT: [&str; 3] = ["M18 20a6 6 0 0 0-12 0", "M8 10a4 4 0 1 0 8 0a4 4 0 1 0-8 0", "M2 12a10 10 0 1 0 20 0a10 10 0 1 0-20 0"];

/// How full this chat's context is, from 0 to 100, once Claude Code has said it.
fn context(c: &Chat) -> Option<u64> {
    c.session.context.map(|(used, most)| (used * 100 / most.max(1)).min(100))
}

/// Whether the ring has anything to say: an account or a number.
fn has_content(c: &Chat) -> bool {
    !c.accounts.is_empty() || context(c).is_some() || !c.session.limits.is_empty()
}

pub fn toggle() {
    // One floating card at a time: opening the usage popover closes the branch list.
    crate::branch::close();
    chat::with(|c| c.usage_open = !c.usage_open);
}

pub fn close() {
    chat::with(|c| c.usage_open = false);
}

/// The ring, as a header button lit while its popover is open. None until there is an account or a number to show.
pub fn trigger(c: &Chat, tight: bool) -> Option<Node> {
    if !has_content(c) {
        return None;
    }
    let percent = context(c);
    let tone = match percent {
        Some(p) if p >= 90 => "danger",
        Some(p) if p >= 70 => "warn",
        _ => "info",
    };
    // The prompt cache keeps what Claude has read, so the next message is cheaper and quicker while it is warm: counted down
    // from the last request by the host's clock, which the chat redraws for while Wings is in front.
    let cache = c.session.meter.cache(host::now() as u64);
    let title = match (percent, cache) {
        (Some(p), Some(warm)) => format!("This chat has used {p}% of what Claude can keep in mind · {warm}. Your account and limits"),
        (Some(p), None) => format!("This chat has used {p}% of what Claude can keep in mind. Your account and limits"),
        (None, _) => "Your account and limits".to_owned(),
    };
    let numbers = c.usage_in_ring.then(|| numbers(c, tight)).filter(|said| !said.is_empty());
    Some(
        Node::new("Button")
            .prop("variant", if c.usage_open { "secondary" } else { "ghost" })
            .prop("size", if numbers.is_some() { "sm" } else { "icon-sm" })
            .prop("label", "Account and limits")
            .prop("title", title)
            .on("onClick", |_| toggle())
            .child(face(percent.unwrap_or(0) as f64, tone))
            .maybe(numbers.map(|said| text(said).prop("size", "small").prop("weight", "medium")))
            .key("ring"),
    )
}

/// The numbers beside the ring: this chat's context, then the 5-hour and weekly limits, as far as they are known. A tight
/// header keeps to the chat's percent.
fn numbers(c: &Chat, tight: bool) -> String {
    let mut parts: Vec<String> = context(c).map(|p| format!("{p}%")).into_iter().collect();
    if !tight {
        for (label, used, _) in &c.session.limits {
            parts.push(format!("{} {used}%", if *label == "5h" { "5h" } else { "wk" }));
        }
    }
    parts.join(" · ")
}

/// A 26-point drawing: the account's mark (an asterisk) on a faint well, with a ring round it, `percent` of it drawn over a
/// faint track. One colour, the level's: the drawing takes one tone.
fn face(percent: f64, tone: &str) -> Node {
    let (mid, ring) = (14.0_f64, 12.2_f64);
    let angle = percent.clamp(0.0, 99.9) / 100.0 * TAU;
    let (x, y) = (mid + ring * angle.sin(), mid - ring * angle.cos());
    let round = |n: f64| (n * 100.0).round() / 100.0;
    let mut shapes = vec![
        json!(["circle", { "cx": mid, "cy": mid, "r": ring, "opacity": 0.22 }]),
        json!(["circle", { "cx": mid, "cy": mid, "r": 9.4, "fill": "currentColor", "stroke": "none", "opacity": 0.1 }]),
    ];
    if percent > 0.0 {
        let arc = format!("M {mid} {} A {ring} {ring} 0 {} 1 {:.2} {:.2}", mid - ring, u8::from(angle > PI), x, y);
        shapes.push(json!(["path", { "d": arc }]));
    }
    // The mark: three strokes through the middle.
    for turn in [0.0_f64, 60.0, 120.0] {
        let (dx, dy) = (4.4 * turn.to_radians().sin(), 4.4 * turn.to_radians().cos());
        shapes.push(json!(["line", { "x1": round(mid - dx), "y1": round(mid - dy), "x2": round(mid + dx), "y2": round(mid + dy), "strokeWidth": 1.5 }]));
    }
    Node::new("Svg")
        .prop("viewBox", "0 0 28 28")
        .prop("size", 26)
        .prop("tone", tone)
        .prop("fill", "none")
        .prop("stroke", "currentColor")
        .prop("strokeWidth", 2.2)
        .prop("strokeLinecap", "round")
        .prop("shapes", shapes)
}

/// `main` with the popover floating over its right side while it is open.
pub fn floating(c: &Chat, main: Node) -> Node {
    let usage = c.usage_open && has_content(c);
    // The branch list floats here too, under the header, while the usage popover is shut.
    let branches = (!usage).then(|| crate::branch::panel(c)).flatten();
    let open = usage || branches.is_some();
    // It spans the page, so it also tells the chat when the page is too narrow for the header's words (`view::HEAD_FULL`):
    // the header then keeps to icons and counts, where its buttons squeezed and drew over each other. Pinned, so the card
    // still opens in a narrow page.
    let split = Node::new("Split")
        .prop("defaultSize", FRAME)
        .prop("side", "end")
        .prop("float", true)
        .prop("pinned", true)
        .prop("collapseBelow", crate::view::HEAD_FULL)
        .on("onNarrow", |payload| chat::set_narrow(payload["narrow"].as_bool().unwrap_or(false), false));
    // A press outside and Escape close it, so the handler is only there while it is open: it covers the page.
    let split = if open { split.on("onClose", |_| {
        close();
        crate::branch::close();
    }) } else { split };
    split.child(Node::new("Slot").prop("name", "start").child(main)).child(Node::new("Slot").prop("name", "end").children(if usage { Some(popover(c)) } else { branches }))
}

/// The card: the accounts, a divider, the three limits.
fn popover(c: &Chat) -> Node {
    let accounts: Vec<Node> = c
        .accounts
        .iter()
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
        bars.push(gauge("This chat", percent as f64, (70, 90), Some("How much Claude can keep in mind".into())).key("limit-chat"));
    }
    let now = host::now();
    for (label, used, resets) in &c.session.limits {
        let (name, note) = match (*label == "5h", resets) {
            (true, Some(ms)) => ("Next 5 hours", format!("Resets at {}", clock(*ms))),
            (true, None) => ("Next 5 hours", "Resets in a few hours".to_owned()),
            (false, Some(ms)) => ("This week", format!("Resets {}", WEEKDAYS[local(*ms as i64).weekday as usize % 7])),
            (false, None) => ("This week", "Resets once a week".to_owned()),
        };
        // Whether the rate so far runs the limit out before the reset, said after when it resets.
        let window = if *label == "5h" { pace::FIVE_HOUR_MS } else { pace::SEVEN_DAY_MS };
        let note = match pace::pace(*used as f64, *resets, window, now).filter(|paced| paced.tone().is_some()) {
            Some(paced) => format!("{note}. {}", paced.say()),
            None => note,
        };
        bars.push(gauge(name, *used as f64, (80, 95), Some(note)).key(format!("limit-{label}")));
    }
    if bars.is_empty() {
        bars.push(muted("Claude Code hasn't said how much is used yet.").prop("size", "small").key("limits-wait"));
    }
    bars
}

//! The modal an agent's ask to use a site, or to borrow one of the person's tabs, shows, with Allow and Don't allow (`access.rs`).

use crate::protocol::{ACCESS, ACCESS_ASK};
use serde_json::{Value, json};
use std::cell::RefCell;
use wings_plugin::{
    host, messages,
    task::spawn,
    ui::{self, Node, button, empty, loading, muted, notice, slot, stack, text, title},
};

/// Allow waits this long after an ask shows, so a click meant for something else can't land on it.
const ARM_MS: u32 = 1000;

#[derive(Clone)]
struct Ask {
    id: String,
    site: String,
    reason: String,
    agent: String,
    /// The title of the person's tab the agent asks to borrow: none for an ask to use a site.
    tab: Option<String>,
}

#[derive(Default)]
struct Page {
    /// The asks that wait, oldest first, once main has said.
    asks: Option<Vec<Ask>>,
    /// The ask that is first, which Allow waits on.
    shown: Option<String>,
    armed: bool,
    busy: bool,
    error: Option<String>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page::default());
}

fn with<T>(change: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with(|page| change(&mut page.borrow_mut()))
}

/// The person's answer. Wings lets agents use the site only right after the press this runs in.
fn answer(ask: Ask, allow: bool) {
    with(|page| (page.busy, page.error) = (true, None));
    spawn(async move {
        let mut done = Ok(Value::Null);
        if allow && ask.tab.is_none() {
            done = host::web_sites_allow(&format!("https://{}/", ask.site)).await;
        }
        if done.is_ok() {
            done = messages::ask(ACCESS_ASK, json!({ "id": ask.id, "allow": allow })).await;
        }
        with(|page| (page.busy, page.error) = (false, done.err()));
    });
}

fn view() -> Vec<Node> {
    with(|page| {
        let Some(asks) = &page.asks else { return vec![loading()] };
        let Some(first) = asks.first() else {
            return vec![empty("Nothing to answer", "When an agent asks to use a site with sign-ins you imported, or to borrow one of your tabs, it shows here.")];
        };
        let more = if asks.len() > 1 { format!(" {} more waiting.", asks.len() - 1) } else { String::new() };
        let (deny, allow) = (first.clone(), first.clone());
        let (head, who, warning) = match &first.tab {
            Some(tab) => (
                "Let an agent use your tab?".to_owned(),
                format!("\"{}\" wants to use your tab \"{tab}\" ({}).{more}", first.agent, first.site),
                "It can read and act on the page, signed in as you, until you take the tab back: its More menu has Take back.",
            ),
            None => (
                format!("Let agents use {}?", first.site),
                format!("\"{}\" asks.{more}", first.agent),
                "They can read and act on it, and the sites under it, signed in as you. You can turn it off in Browser settings.",
            ),
        };
        let body = stack()
            .prop("gap", "m")
            .child(title(head))
            .child(stack().prop("gap", "xs").child(muted(who)).child(text(first.reason.as_str())))
            .child(muted(warning).prop("size", "small"))
            .maybe(page.error.as_deref().map(|error| notice("danger", error)))
            .child(ui::actions(
                Some(button("Don't allow", "ghost", page.busy, move || answer(deny.clone(), false))),
                [button("Allow", "default", false, move || answer(allow.clone(), true)).disabled(page.busy || !page.armed)],
            ));
        vec![Node::new("Page").child(slot("body", body))]
    })
}

fn hear(asks: &Value) {
    let word = |ask: &Value, key: &str| ask[key].as_str().unwrap_or_default().to_owned();
    let asks: Vec<Ask> = asks.as_array().into_iter().flatten().map(|ask| Ask { id: word(ask, "id"), site: word(ask, "site"), reason: word(ask, "reason"), agent: word(ask, "agent"), tab: ask["tab"].as_str().map(str::to_owned) }).collect();
    let first = asks.first().map(|ask| ask.id.clone());
    let moved = with(|page| {
        let moved = page.shown != first;
        (page.asks, page.shown) = (Some(asks), first.clone());
        page.armed &= !moved;
        moved
    });
    if let (true, Some(first)) = (moved, first) {
        spawn(async move {
            host::sleep(ARM_MS).await;
            with(|page| page.armed = page.shown.as_ref() == Some(&first));
        });
    }
}

#[cfg_attr(not(test), unsafe(no_mangle))]
pub fn start() {
    wings_plugin::run(view);
    messages::want(ACCESS, hear);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::rc::Rc;
    use wings_plugin::host::testing;

    fn drawn() -> String {
        ui::export(view()).0.to_string()
    }

    fn asks() -> Value {
        json!([{ "id": "1", "site": "github.com", "reason": "To read the README", "agent": "Fix login bug" }, { "id": "2", "site": "a.com", "reason": "x", "agent": "B" }])
    }

    fn first() -> Ask {
        with(|page| page.asks.as_ref().unwrap()[0].clone())
    }

    #[test]
    fn it_says_which_site_who_asks_and_why_and_allow_waits_a_second() {
        with(|page| *page = Page::default());
        hear(&asks());
        for words in ["Let agents use github.com?", "\\\"Fix login bug\\\" asks. 1 more waiting.", "To read the README", "signed in as you", "Don't allow"] {
            assert!(drawn().contains(words), "{words}: {}", drawn());
        }
        assert!(!with(|page| page.armed));
        testing::settle();
        testing::fire_timers();
        testing::settle();
        assert!(with(|page| page.armed));
        // The next ask waits its own second.
        hear(&json!([asks()[1]]));
        assert!(!with(|page| page.armed) && drawn().contains("Let agents use a.com?"));
        hear(&json!([]));
        assert!(drawn().contains("Nothing to answer"));
    }

    #[test]
    fn allow_lets_the_site_in_and_dont_allow_asks_wings_for_nothing() {
        with(|page| *page = Page::default());
        hear(&asks());
        let sent = Rc::new(RefCell::new(Vec::new()));
        let seen = sent.clone();
        testing::answer(move |method, params| {
            if method == "webSites" {
                seen.borrow_mut().push(params.clone());
            }
            Ok(Value::Null)
        });
        answer(first(), false);
        testing::settle();
        assert!(sent.borrow().is_empty());
        answer(first(), true);
        testing::settle();
        assert_eq!(*sent.borrow(), [json!({ "action": "allow", "url": "https://github.com/" })]);
        // What Wings refuses shows, and the ask stays.
        testing::answer(|_, _| Err("only right after you click".into()));
        answer(first(), true);
        testing::settle();
        assert!(drawn().contains("only right after you click") && drawn().contains("Let agents use github.com?"));
    }
}

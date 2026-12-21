//! An agent asks to use its tab's site, which has imported sign-ins, or to borrow one of the person's own tabs: the modal
//! (`access_page.rs`) shows the site (and the tab) and why, and the tool call waits for the person's answer. Main keeps what
//! waits; the modal lets agents use the site (`webSites`), as Wings takes that only from the page the person pressed Allow in.
//! Allowing a tab only answers its ask: the page moves the tab.

use crate::protocol::{ACCESS, ACCESS_ASK};
use serde_json::{Value, json};
use wings_plugin::{
    approvals::{Answer, Approvals},
    host, messages,
};

const VIEW: &str = "access";

struct Ask {
    site: String,
    reason: String,
    /// The name of the agent that asks.
    agent: String,
    /// The title of the person's tab the agent asks to borrow: none for an ask to use a site.
    tab: Option<String>,
}

thread_local! {
    static ASKS: Approvals<Ask> = Approvals::new(VIEW, || messages::publish(ACCESS, &waiting()));
}

/// What waits for the person, oldest first.
pub(crate) fn waiting() -> Value {
    ASKS.with(|asks| asks.waiting(|id, ask| json!({ "id": id, "site": ask.site, "reason": ask.reason, "agent": ask.agent, "tab": ask.tab }))).into()
}

pub fn start() {
    messages::publish_on_want(ACCESS, waiting);
    messages::answer(ACCESS_ASK, |answer| async move { answered(&answer) });
}

/// The person's answer to an ask. Allowing a site answers every ask for it that waits; an ask for a tab is answered alone.
fn answered(answer: &Value) -> Result<Value, String> {
    const GONE: &str = "That request is gone: the agent stopped waiting.";
    let (id, allow) = (answer["id"].as_str().unwrap_or_default(), answer["allow"] == true);
    let (site, tab) = ASKS.with(|asks| asks.waiting(|known, ask| (known == id).then(|| (ask.site.clone(), ask.tab.is_some())))).into_iter().flatten().next().ok_or(GONE)?;
    let same = ASKS.with(|asks| asks.waiting(|known, ask| (known == id || allow && !tab && ask.tab.is_none() && ask.site == site).then(|| known.to_owned())));
    for id in same.into_iter().flatten() {
        ASKS.with(|asks| asks.answer(&id, allow, GONE))?;
    }
    Ok(Value::Null)
}

/// Whether the person keeps agents from `site` (or a site above it): it has imported sign-ins and they haven't let agents use it.
pub async fn kept_out(site: &str) -> Result<bool, String> {
    Ok(host::web_sites().await?.as_array().into_iter().flatten().any(|known| {
        known["allowed"] != true && known["site"].as_str().is_some_and(|known| site == known || site.ends_with(&format!(".{known}")))
    }))
}

/// Asks the person to let agents use `site`, for `agent`, unless they may already. Fails with what to tell the agent.
pub async fn request(site: &str, reason: &str, agent: &str) -> Result<(), String> {
    if !kept_out(site).await? {
        return Ok(());
    }
    let ask = Ask { site: site.to_owned(), reason: reason.to_owned(), agent: agent.to_owned(), tab: None };
    let title = format!("Let agents use {site}?");
    let answer = ASKS.with(|asks| asks.ask(move |_| ask, move || drop(host::notify(&title, "Allow or deny it in Wings."))));
    match answer.await {
        Answer::Allow => Ok(()),
        Answer::Deny => Err(format!("The person doesn't let agents use {site}. Carry on without it, and don't ask again unless they say so.")),
        Answer::Timeout => Err(format!("The person didn't answer about {site} in time. Ask them in your reply, or carry on without it.")),
        Answer::Unshown => Err(format!("Wings couldn't ask the person about {site}. Ask them in your reply: Browser settings has a switch for each site.")),
    }
}

/// Asks the person to let `agent` use their own tab `tab` at `site`, for `reason`. Fails with what to tell the agent.
pub async fn borrow(tab: &str, site: &str, reason: &str, agent: &str) -> Result<(), String> {
    let ask = Ask { site: site.to_owned(), reason: reason.to_owned(), agent: agent.to_owned(), tab: Some(tab.to_owned()) };
    let answer = ASKS.with(|asks| asks.ask(move |_| ask, || drop(host::notify("An agent asks to use your tab", "Allow or deny it in Wings."))));
    match answer.await {
        Answer::Allow => Ok(()),
        Answer::Deny => Err(format!("The person didn't let you use their tab \"{tab}\". Carry on in your own tab, and don't ask again unless they say so.")),
        Answer::Timeout => Err(format!("The person didn't answer about their tab \"{tab}\" in time. Ask them in your reply, or carry on in your own tab.")),
        Answer::Unshown => Err("Wings couldn't ask the person about their tab. Ask them in your reply: they can give you a tab from its More menu.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};
    use wings_plugin::{host::testing, task::spawn};

    /// Answers the host: github.com is kept from agents, open.com is theirs, and the modal opens or not.
    fn host(shows: bool) {
        testing::answer(move |method, _| match method {
            "webSites" => Ok(json!([{ "site": "github.com", "allowed": false }, { "site": "open.com", "allowed": true }])),
            "openView" if !shows => Err("Opening views isn't available".into()),
            _ => Ok(Value::Null),
        });
    }

    fn ask(site: &str) -> Rc<RefCell<Option<Result<(), String>>>> {
        let out = Rc::new(RefCell::new(None));
        let (slot, site) = (out.clone(), site.to_owned());
        spawn(async move {
            let answer = request(&site, "To read the README", "Fix login bug").await;
            *slot.borrow_mut() = Some(answer);
        });
        testing::settle();
        out
    }

    fn press(at: usize, allow: bool) -> Result<Value, String> {
        let done = answered(&json!({ "id": waiting()[at]["id"], "allow": allow }));
        testing::settle();
        done
    }

    /// An agent refused on a site with imported sign-ins had no way to ask for it.
    #[test]
    fn an_ask_waits_in_the_modal_until_the_person_answers() {
        host(true);
        let out = ask("gist.github.com");
        assert_eq!(waiting(), json!([{ "id": waiting()[0]["id"], "site": "gist.github.com", "reason": "To read the README", "agent": "Fix login bug", "tab": null }]));
        assert!(out.borrow().is_none());
        press(0, true).unwrap();
        assert_eq!((out.borrow().clone(), waiting()), (Some(Ok(())), json!([])));

        let out = ask("github.com");
        press(0, false).unwrap();
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("doesn't let agents use github.com"));
        assert!(answered(&json!({ "id": "1", "allow": true })).unwrap_err().contains("gone"));
    }

    #[test]
    fn allowing_a_site_answers_every_ask_for_it_and_denying_only_the_one() {
        host(true);
        let (first, other, second) = (ask("github.com"), ask("docs.github.com"), ask("github.com"));
        press(0, true).unwrap();
        assert!(first.borrow().is_some() && second.borrow().is_some() && other.borrow().is_none());
        let again = ask("docs.github.com");
        press(0, false).unwrap();
        assert!(other.borrow().is_some() && again.borrow().is_none());
        press(0, false).unwrap();
    }

    #[test]
    fn a_site_agents_may_use_is_not_asked_about_and_one_nobody_can_answer_for_says_so() {
        host(true);
        for site in ["example.com", "open.com", "www.open.com", "notgithub.com"] {
            assert_eq!(ask(site).borrow().clone(), Some(Ok(())), "{site}");
        }
        assert_eq!(waiting(), json!([]));
        let out = ask("github.com");
        testing::fire_timers();
        testing::settle();
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("didn't answer"));
        host(false);
        assert!(ask("github.com").borrow().clone().unwrap().unwrap_err().contains("couldn't ask"));
    }

    /// A tab asked for is answered alone, whatever else waits on the same site, and Allow opens no site to agents.
    #[test]
    fn an_ask_for_a_tab_is_answered_alone_and_says_what_each_answer_means() {
        host(true);
        let ask_tab = || {
            let out = Rc::new(RefCell::new(None));
            let slot = out.clone();
            spawn(async move { *slot.borrow_mut() = Some(borrow("Notes", "github.com", "To read it", "Fix login bug").await) });
            testing::settle();
            out
        };
        let (site, tab, other_tab) = (ask("github.com"), ask_tab(), ask_tab());
        assert_eq!(waiting()[1]["tab"], "Notes");
        press(1, true).unwrap();
        assert_eq!((tab.borrow().clone(), other_tab.borrow().is_none(), site.borrow().is_none()), (Some(Ok(())), true, true), "only that ask");
        press(1, false).unwrap();
        assert!(other_tab.borrow().clone().unwrap().unwrap_err().contains("didn't let you use their tab \"Notes\""));
        // Allowing the site afterwards answers the site's ask, and a tab ask made later is not part of it.
        let later = ask_tab();
        press(0, true).unwrap();
        assert!(site.borrow().is_some() && later.borrow().is_none());
        press(0, false).unwrap();
        let out = ask_tab();
        testing::fire_timers();
        testing::settle();
        assert!(out.borrow().clone().unwrap().unwrap_err().contains("didn't answer about their tab"));
        host(false);
        assert!(ask_tab().borrow().clone().unwrap().unwrap_err().contains("couldn't ask the person about their tab"));
    }
}

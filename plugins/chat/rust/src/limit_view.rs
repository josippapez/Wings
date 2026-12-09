//! The card for a hit usage limit (`limit_wait.rs`) at the foot of the conversation, and what its buttons do: arm one sleep
//! until the reset, after which one message goes if the chat is still open and idle.

use wings_plugin::{
    host, task,
    ui::{Node, button, confirm, muted, row, text},
};

use crate::{
    chat::{self, Chat},
    limit_wait::{self, Phase},
    session::{Outgoing, Provider, WriteId, lines},
};

/// The card, while a limit is hit and Claude isn't working on something else.
pub fn card(c: &Chat) -> Option<Node> {
    let now = host::now();
    let card = c.session.limit.card(now, &crate::ring::limits_of(c))?;
    if c.session.working && card.phase != Phase::Armed {
        return None;
    }
    let (head, small) = limit_wait::lines(&card, now);
    let tick = matches!(card.phase, Phase::Offer | Phase::Armed | Phase::Passed).then(|| crate::auto_continue::tick(c)).flatten();
    let body = [text(head)].into_iter().chain(small.map(|small| muted(small).prop("size", "small"))).chain(tick);
    let not_now = button("Not now", "ghost", false, dismiss);
    let actions = row().prop("grow", true).prop("gap", "s").prop("justify", "end");
    let actions = match card.phase {
        Phase::Offer => actions.child(not_now).child(button("Continue when it resets", "default", false, arm)),
        Phase::Armed => actions.child(button("Cancel", "outline", false, unarm)),
        Phase::Passed => actions.child(not_now).child(button("Continue", "default", false, send_now)),
        Phase::Far | Phase::Unknown | Phase::Skipped(_) => actions.child(not_now),
    };
    Some(confirm("Usage limit reached", body, [actions]).key("limit-wait"))
}

/// "Continue when it resets": sleeps until then, once. Wings lets the message go then without another click only
/// because this click armed it (`processArm`), so it is armed with Wings here, in the click.
pub fn arm() {
    arm_as(None);
}

/// `arm`, in a click, or by the choice you made for the session `by_choice`.
fn arm_as(by_choice: Option<String>) {
    let armed = chat::with(|c| {
        let resets = c.session.limit.resets_at(&c.session.limits)?;
        let (generation, delay) = c.session.limit.arm(resets, host::now())?;
        c.session.limit.by_choice = by_choice.is_some();
        Some((generation, delay, resets, c.input.clone()))
    });
    let Some((generation, delay, resets, input)) = armed else {
        return;
    };
    if let Some(input) = input {
        let held = match &by_choice {
            Some(session) => input.arm_by_choice(session, limit_wait::CONTINUE, resets),
            None => input.arm(Some(limit_wait::CONTINUE), resets),
        };
        task::spawn(async move {
            // A Wings that won't hold it would refuse the message at the reset: the card offers the button again.
            if held.await.is_err() {
                chat::with(|c| {
                    if c.session.limit.generation == generation {
                        c.session.limit.unarm();
                    }
                });
                chat::save_tab();
            }
        });
    }
    sleep(generation, delay);
    chat::save_tab();
}

/// The shortest time between two messages the chat sends by itself, should a limit be hit again at once.
const AUTO_EVERY_MS: f64 = 600_000.0;

/// Arms the continue where you let the chat go on by itself (`auto_continue`): a limit it was stopped by, with nothing
/// left to do and no arm you took back.
pub(crate) fn auto() {
    if let Some(session) = auto_session() {
        arm_as(Some(session));
    }
}

fn auto_session() -> Option<String> {
    chat::with(|c| {
        let limit = &c.session.limit;
        let waits = limit.hit.is_some() && limit.armed.is_none() && limit.skipped.is_none() && !limit.waived;
        let now = host::now();
        let may = c.auto_continue.on() && c.input.is_some() && !c.session.working && now - c.auto_sent >= AUTO_EVERY_MS;
        (waits && may).then(|| c.session.id.clone()).flatten()
    })
}

/// Claude Code runs again after a restart of the chat or of Wings: goes on by itself where you let it, at the reset or,
/// when that has passed meanwhile, now. Only here: a limit hit again whose reset has passed already waits for your click.
pub(crate) fn auto_after_start() {
    auto();
    let Some(session) = auto_session() else { return };
    let passed = chat::with(|c| {
        let resets = c.session.limit.resets_at(&c.session.limits).filter(|resets| *resets <= host::now())?;
        Some((resets, c.run, c.input.clone()?))
    });
    let Some((resets, run, input)) = passed else { return };
    let held = input.arm_by_choice(&session, limit_wait::CONTINUE, resets);
    task::spawn(async move {
        let go = held.await.is_ok() && chat::with(|c| c.run == run && !c.session.working && c.session.limit.hit.is_some() && c.draft.trim().is_empty() && c.images.is_empty());
        if go {
            send_now();
            chat::save_tab();
        }
    });
}

/// You turned it off: a wait it armed is taken back, and turned on again it may arm once more.
pub(crate) fn unarm_auto() {
    if chat::with(|c| c.session.limit.armed.is_some() && c.session.limit.by_choice) {
        unarm();
        chat::with(|c| c.session.limit.waived = false);
    }
}

/// Takes the wait back, and keeps the card.
fn unarm() {
    let input = chat::with(|c| {
        c.session.limit.unarm();
        c.input.clone()
    });
    if let Some(input) = input {
        drop(input.arm(None, 0.0));
    }
    chat::save_tab();
}

/// "Not now".
fn dismiss() {
    chat::with(|c| c.session.limit.dismiss());
    chat::save_tab();
}

/// The card again after a start of the tab, for the reset it kept (`Chat::limit_resume`). Called as the chat begins. It
/// is not armed again: what your click armed with Wings is gone with the Wings that quit, so the card asks the click
/// again ("Continue when it resets", or "Continue" once it has reset).
pub(crate) fn resume(c: &mut Chat) {
    let Some(resets) = c.limit_resume.take() else {
        return;
    };
    c.session.limit.offer(resets, host::now());
}

/// The one sleep of an arm: the host's timer, not a poll.
fn sleep(generation: u32, delay: u32) {
    task::spawn(async move {
        host::sleep(delay).await;
        fire(generation);
    });
}

/// The reset came: sends the message when `LimitWait::fire` says to.
pub(crate) fn fire(generation: u32) {
    let send = chat::with(|c| {
        let (open, idle, empty) = (c.input.is_some(), !c.session.working, c.draft.trim().is_empty() && c.images.is_empty());
        c.session.limit.fire(generation, open, idle, empty)
    });
    if let Some(said) = send {
        say(said);
    }
    chat::save_tab();
}

/// "Continue", once it has reset: the terminal's own message, now.
fn send_now() {
    say(limit_wait::CONTINUE);
}

/// Sends `said` as your message. When Claude Code doesn't get it, the chat says so and isn't left working on it.
fn say(said: &'static str) {
    let written = chat::with(|c| {
        let input = c.input.clone()?;
        c.requests += 1;
        c.auto_sent = host::now();
        let line = lines(c.session.provider().send(Outgoing::text(said), WriteId { stamp: host::now() as u64, n: c.requests }))?;
        c.doing = (c.session.activity(), host::now() as u64);
        Some((input, line))
    });
    if let Some((input, line)) = written {
        let wrote = input.write(&line);
        task::spawn(async move {
            if let Err(error) = wrote.await {
                chat::with(|c| {
                    c.session.working = false;
                    c.session.say(crate::session::Item::Error(format!("Claude Code didn't get the message to continue: {error}")));
                });
                chat::report_agent();
            }
        });
        crate::reattach::sync();
    }
    chat::report_agent();
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use wings_plugin::{host, task};

    use crate::{chat::with, session::Item};

    use super::*;

    const RESET: f64 = 1_795_000_000_000.0 + 3_600_000.0;

    /// Wings answering every call, keeping them.
    fn wings() -> std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> {
        let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(Value::Null)
        });
        host::testing::set_now(1_795_000_000_000.0);
        calls
    }

    /// A chat that runs Claude Code, with the limit hit by `rate_limit_event` and the turn's result.
    fn limited() -> std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> {
        let calls = wings();
        let process = host::spawn("claude", &[], "/work/shop", "", |_| {});
        with(|c| {
            c.session = crate::session::Session::default();
            c.draft.clear();
            c.input = Some(process.input().into());
            c.session.send("go on", &[], 1, 1);
        });
        let said = "You've hit your 5-hour limit · resets 4:00pm";
        for line in [
            json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected", "resetsAt": RESET / 1000.0, "rateLimitType": "five_hour" } }),
            json!({ "type": "result", "subtype": "success", "is_error": true, "result": said }),
        ] {
            with(|c| c.session.hear(&line));
        }
        calls
    }

    fn writes(calls: &std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>>) -> Vec<String> {
        task::block_on(async {});
        calls.borrow().iter().filter(|(method, _)| method == "processWrite").map(|(_, params)| params["text"].as_str().unwrap().to_owned()).collect()
    }

    fn continues(writes: &[String]) -> usize {
        writes.iter().filter(|write| write.contains(limit_wait::CONTINUE)).count()
    }

    #[test]
    fn the_card_shows_for_the_hit_limit_and_not_while_claude_works() {
        let _ = limited();
        assert!(with(|c| card(c).is_some()));
        with(|c| c.session.send("again", &[], 2, 2));
        assert!(with(|c| card(c).is_none()), "a message of yours ends the wait");
    }

    #[test]
    fn arming_and_the_reset_send_exactly_one_continue() {
        let calls = limited();
        arm();
        let generation = with(|c| {
            assert_eq!(c.session.limit.armed, Some(RESET));
            c.session.limit.generation
        });
        fire(generation);
        fire(generation);
        let sent = writes(&calls);
        assert_eq!(continues(&sent), 1, "{sent:?}");
        assert!(with(|c| c.session.items.iter().any(|item| matches!(item, Item::User(said) if said == limit_wait::CONTINUE)) && c.session.working));
    }

    #[test]
    fn a_message_typed_or_sent_meanwhile_or_a_closed_chat_sends_nothing() {
        // Sent: the arm was dropped.
        let calls = limited();
        arm();
        let generation = with(|c| c.session.limit.generation);
        with(|c| c.session.send("never mind", &[], 3, 3));
        fire(generation);
        assert_eq!(continues(&writes(&calls)), 0);
        // Typed, not sent.
        let calls = limited();
        arm();
        let generation = with(|c| {
            c.draft = "half a thought".into();
            c.session.limit.generation
        });
        fire(generation);
        assert_eq!(continues(&writes(&calls)), 0);
        with(|c| c.draft.clear());
        // The chat's Claude Code is gone.
        let calls = limited();
        arm();
        let generation = with(|c| {
            c.input = None;
            c.session.limit.generation
        });
        fire(generation);
        assert_eq!(continues(&writes(&calls)), 0);
    }

    #[test]
    fn a_reset_the_tab_kept_offers_the_button_again_as_the_chat_begins() {
        let calls = wings();
        with(|c| {
            c.limit_resume = Some(RESET);
            chat::begin(c);
            assert_eq!(c.session.limit.armed, None, "what was armed with Wings is gone with it");
            assert_eq!(c.limit_resume, None);
            assert!(card(c).is_some());
        });
        // "Not now" drops the card, and the tab keeps no arm.
        dismiss();
        let saved = calls.borrow().iter().rev().find(|(method, _)| method == "setTabState").map(|(_, params)| params["state"]["limitArmed"].clone());
        assert_eq!(saved, Some(Value::Null));
    }

    /// A hit limit is kept with the tab as soon as it's heard, not only once armed: a chat that starts again (a plugin
    /// update, Wings restarting) reads Claude Code's transcript, which says nothing of the limit.
    #[test]
    fn a_hit_limit_is_kept_with_the_tab_so_a_restarted_chat_shows_the_card_again() {
        let calls = wings();
        let saved = || calls.borrow().iter().rev().find(|(method, _)| method == "setTabState").map(|(_, params)| params["state"]["limitArmed"].clone());
        let run = with(|c| {
            c.session = crate::session::Session::default();
            c.run
        });
        chat::hear(run, &json!({ "type": "rate_limit_event", "rate_limit_info": { "status": "rejected", "resetsAt": RESET / 1000.0, "rateLimitType": "five_hour" } }));
        chat::hear(run, &json!({ "type": "result", "subtype": "success", "is_error": true, "result": "You've hit your 5-hour limit · resets 4:00pm" }));
        assert_eq!(saved(), Some(json!(RESET)));
        let kept = saved().and_then(|kept| kept.as_f64());
        with(|c| {
            c.session = crate::session::Session::default();
            c.limit_resume = kept;
            chat::begin(c);
            assert!(card(c).is_some());
        });
    }

    /// A chat let go on by itself (`autoContinue`), its limit hit; what it asked Wings.
    fn let_go_on() -> std::rc::Rc<std::cell::RefCell<Vec<(String, Value)>>> {
        let calls = limited();
        with(|c| {
            c.session.id = Some("s-1".into());
            c.session.working = false;
            c.auto_continue = limit_wait::Choice { all: true, session: None };
            c.auto_sent = f64::NEG_INFINITY;
        });
        calls
    }

    fn arms(calls: &std::cell::RefCell<Vec<(String, Value)>>) -> Vec<Value> {
        calls.borrow().iter().filter(|(method, params)| method == "processArm" && !params["text"].is_null()).map(|(_, params)| params.clone()).collect()
    }

    /// Each hit limit waited for a click on the card, however often you would have pressed it.
    #[test]
    fn a_chat_let_go_on_arms_by_itself_once_and_continues_at_the_reset() {
        let calls = let_go_on();
        auto();
        auto();
        task::block_on(async {});
        let armed = arms(&calls);
        assert_eq!(armed.len(), 1);
        assert_eq!((armed[0]["text"].as_str(), armed[0]["at"].as_f64(), armed[0]["session"].as_str()), (Some(limit_wait::CONTINUE), Some(RESET), Some("s-1")));
        fire(with(|c| c.session.limit.generation));
        task::block_on(async {});
        assert_eq!(continues(&writes(&calls)), 1);
        // Hit again at once: not before a while has passed.
        with(|c| {
            c.session.working = false;
            c.session.limit.hit = Some(limit_wait::Hit { window: None, resets_at: Some(RESET) });
        });
        auto();
        assert_eq!(arms(&calls).len(), 1);
    }

    #[test]
    fn a_chat_not_let_go_on_working_or_whose_wait_you_took_back_arms_nothing() {
        let calls = let_go_on();
        with(|c| c.auto_continue = limit_wait::Choice { all: true, session: Some(false) });
        auto();
        with(|c| {
            c.auto_continue.session = None;
            c.session.working = true;
        });
        auto();
        with(|c| c.session.working = false);
        assert!(arms(&calls).is_empty());
        auto();
        unarm();
        auto();
        assert_eq!(arms(&calls).len(), 1, "Cancel holds for this limit");
        with(|c| assert!(card(c).is_some()));
    }

    /// Turning it off for every chat left a chat that had armed by it armed, so it went on anyway.
    #[test]
    fn turning_it_off_takes_back_what_it_armed_and_leaves_what_you_armed_by_hand() {
        let calls = let_go_on();
        auto();
        task::block_on(async {});
        unarm_auto();
        task::block_on(async {});
        assert_eq!(with(|c| c.session.limit.armed), None);
        assert_eq!(calls.borrow().iter().rev().find(|(method, _)| method == "processArm").map(|(_, params)| params["text"].clone()), Some(Value::Null));
        auto();
        assert_eq!(arms(&calls).len(), 2, "on again, it arms again");
        unarm_auto();
        arm();
        unarm_auto();
        assert_eq!(with(|c| c.session.limit.armed), Some(RESET), "armed by your click");
    }

    /// A reset that passed while Wings was closed goes on as the chat starts again; a limit hit with its reset in the past
    /// waits for your click, so it can't go on and on.
    #[test]
    fn a_reset_that_passed_while_the_chat_was_closed_goes_on_as_it_starts_and_at_no_other_time() {
        let calls = let_go_on();
        host::testing::set_now(RESET + 60_000.0);
        auto();
        task::block_on(async {});
        assert_eq!(continues(&writes(&calls)), 0);
        auto_after_start();
        task::block_on(async {});
        assert_eq!((arms(&calls).len(), continues(&writes(&calls))), (1, 1));
    }

    #[test]
    fn a_wings_that_refuses_the_choice_leaves_the_card_to_your_click() {
        let _ = let_go_on();
        host::testing::answer(|method, _| if method == "processArm" { Err("A page can write to a program only right after you click or type in it".into()) } else { Ok(Value::Null) });
        auto();
        task::block_on(async {});
        with(|c| assert!(c.session.limit.armed.is_none() && c.session.limit.waived));
        auto_after_start();
        with(|c| assert!(c.session.limit.armed.is_none()));
    }

    /// The click arms the message with Wings, which lets it go at the reset without another click; Cancel takes it back.
    #[test]
    fn the_click_arms_the_continue_with_wings_and_cancel_takes_it_back() {
        let calls = limited();
        arm();
        task::block_on(async {});
        let arms: Vec<Value> = calls.borrow().iter().filter(|(method, _)| method == "processArm").map(|(_, params)| params.clone()).collect();
        assert_eq!(arms.len(), 1);
        assert_eq!((arms[0]["text"].as_str(), arms[0]["at"].as_f64()), (Some(limit_wait::CONTINUE), Some(RESET)));
        unarm();
        let last = calls.borrow().iter().rev().find(|(method, _)| method == "processArm").map(|(_, params)| params["text"].clone());
        assert_eq!(last, Some(Value::Null));
    }

    /// A Wings that won't hold the message (refused, or one before 0.2.93) leaves the card offering the button again.
    #[test]
    fn a_refused_arm_leaves_the_card_offering_the_button() {
        let _ = limited();
        host::testing::answer(|method, _| if method == "processArm" { Err("A page can write to a program only right after you click or type in it".into()) } else { Ok(Value::Null) });
        arm();
        task::block_on(async {});
        assert_eq!(with(|c| c.session.limit.armed), None);
    }

    /// The message that didn't reach Claude Code says so, and the chat isn't left working on it.
    #[test]
    fn a_continue_claude_code_never_got_leaves_the_chat_idle_with_why() {
        let _ = limited();
        arm();
        let generation = with(|c| c.session.limit.generation);
        host::testing::answer(|method, _| if method == "processWrite" { Err("A page can write to a program only right after you click or type in it".into()) } else { Ok(Value::Null) });
        fire(generation);
        task::block_on(async {});
        with(|c| {
            assert!(!c.session.working);
            assert!(c.session.items.iter().any(|item| matches!(item, Item::Error(said) if said.contains("didn't get the message to continue"))));
        });
    }
}

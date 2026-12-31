//! Two windows on a made-up network, one asking the other to let it in.

use std::{path::PathBuf, sync::Arc, time::Duration};

use gpui::{TestApp, TestAppWindow};
use wings_computers::{Allowed, Store, nearby::Pretend, pair::Opened};

use super::*;
use crate::workspace::{plugin_tests::until, tests::open_config};

const HOST_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";

type LetIn = fn(&Asker) -> Result<Opened, NotOpened>;

fn opened(_: &Asker) -> Result<Opened, NotOpened> {
    let addresses = vec!["192.0.2.7".into()];
    Ok(Opened { user: "sam".into(), port: 22, host_key: HOST_KEY.into(), os: "Windows 11".into(), family: Family::Windows, addresses })
}

/// A window on Settings, Environments, with its computers in a folder of its own.
fn open(name: &str, network: &Pretend, let_in: LetIn) -> (TestApp, TestAppWindow<Workspace>, PathBuf) {
    static OPENED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let count = OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("wings-native-computers-{name}-{}-{count}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (app, mut window) = open_config(|config| config.computers = Some(dir.clone()));
    let outside =
        Outside { network: Arc::new(network.clone()), can_let_in: true, let_in, shut_out: |_| Ok(()), check: |_, _| Ok(()), leave: |_, _, _| Ok(()) };
    window.update(|w, window, cx| w.sample_environments(outside, window, cx));
    window.draw();
    (app, window, dir)
}

/// The PC shows itself, the laptop finds and asks it, and both show a number.
fn asked(let_in: LetIn) -> [(TestApp, TestAppWindow<Workspace>, PathBuf); 2] {
    let network = Pretend::default();
    let (pc_app, mut pc, pc_dir) = open("pc", &network, let_in);
    let (app, mut laptop, dir) = open("laptop", &network, opened);
    pc.update(|w, _, cx| w.show_computer(true, cx));
    laptop.update(|w, _, cx| w.add_computer(cx));
    let adding = |w: &Workspace| w.computers.adding.as_ref().is_some_and(|adding| !adding.list.is_empty() && adding.finder.is_some());
    until(&app, &mut laptop, "the PC was never found", adding);
    laptop.update(|w, _, cx| {
        let there = w.computers.adding.as_ref().unwrap().list[0].clone();
        w.ask_computer(there, cx)
    });
    until(&pc_app, &mut pc, "the PC was never asked", |w| w.computers.question.is_some());
    let number = |w: &Workspace| w.computers.adding.as_ref()?.asked.as_ref()?.number.clone();
    until(&app, &mut laptop, "the laptop shows no number", |w| number(w).is_some());
    assert_eq!(laptop.read(|w, _| number(w)), pc.read(|w, _| w.computers.question.as_ref().map(|question| question.number.clone())));
    [(pc_app, pc, pc_dir), (app, laptop, dir)]
}

#[test]
fn allowed_on_the_pc_it_is_added_on_the_laptop_and_both_keep_it() {
    let [(pc_app, mut pc, pc_dir), (app, mut laptop, dir)] = asked(opened);
    // A press as the question comes up was meant for something else.
    pc.update(|w, _, cx| w.answer_computer(true, cx));
    assert!(pc.read(|w, _| !w.computers.question.as_ref().unwrap().working));
    pc_app.advance_clock(ARM_AFTER);
    pc_app.run_until_parked();
    pc.update(|w, _, cx| w.answer_computer(true, cx));
    assert_eq!(Store::load(&pc_dir).unwrap().allowed.len(), 1, "kept before the setup, which goes on when Wings closes");
    until(&pc_app, &mut pc, "the PC never let it in", |w| w.computers.question.is_none());
    assert!(pc.read(|w, _| !w.computer_shown()), "one is let in at a time");
    let ready = |w: &Workspace| w.computers.adding.as_ref().and_then(|adding| adding.asked.as_ref()).is_some_and(|asked| asked.opened.is_some());
    until(&app, &mut laptop, "the laptop never got its answer", ready);
    // Whoever answered isn't taken for the PC until you say that it showed the number.
    assert!(laptop.read(|w, _| w.computers.store.as_ref().unwrap().computers.is_empty()));
    laptop.update(|w, _, cx| w.confirm_computer(cx));
    assert!(laptop.read(|w, _| w.computers.adding.is_none()));
    let kept = Store::load(&dir).unwrap();
    assert_eq!((kept.computers[0].user.as_str(), kept.computers[0].host_key.as_str()), ("sam", HOST_KEY));
    let allowed = Store::load(&pc_dir).unwrap().allowed;
    assert!(matches!(&allowed[..], [Allowed { key, .. }] if *key == kept.public_key().unwrap()), "{allowed:?}");
    until(&app, &mut laptop, "the computer was never checked", |w| w.computers.checks.values().any(Result::is_ok));

    // Your own name for it and a folder, kept as Settings closes.
    let id = kept.computers[0].id.clone();
    laptop.update(|w, window, cx| {
        let fields = &w.computers.fields[&id];
        fields.name.update(cx, |field, _| field.set_text("Gaming PC".into()));
        fields.start_in.update(cx, |field, _| field.set_text("C:\\Projects".into()));
        w.close_settings(window, cx);
    });
    let kept = Store::load(&dir).unwrap();
    assert_eq!((kept.computers[0].handle(), kept.computers[0].start_in.as_deref()), ("gaming-pc".into(), Some("C:\\Projects")));

    laptop.update(|w, _, cx| w.remove_computer(&id, cx));
    until(&app, &mut laptop, "the computer was never removed", |w| w.computers.store.as_ref().unwrap().computers.is_empty());
    pc.update(|w, _, cx| w.shut_computer_out(&allowed[0].key, cx));
    until(&pc_app, &mut pc, "the laptop was never shut out", |w| w.computers.store.as_ref().unwrap().allowed.is_empty());
    assert!(Store::load(&dir).unwrap().computers.is_empty() && Store::load(&pc_dir).unwrap().allowed.is_empty());
    [dir, pc_dir].map(|dir| std::fs::remove_dir_all(dir).unwrap());
}

/// It looked for itself under another id each time Wings started, and so found itself.
#[test]
fn a_computer_keeps_its_own_id_before_any_other_is_added() {
    let (_app, mut window, dir) = open("own-id", &Pretend::default(), opened);
    assert_eq!(window.read(|w, _| w.computers.store.as_ref().unwrap().id.clone()), Store::load(&dir).unwrap().id);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refused_or_failed_on_the_pc_nothing_is_kept_and_the_laptop_says_why() {
    for (allow, let_in, why, stays) in [
        (false, opened as LetIn, "the answer was no", 0),
        (true, |_| Err("Windows said no.".into()), "Windows said no.", 0),
        // Its key got there, so it is listed to be taken off again.
        (true, |_| Err(NotOpened { why: "The server doesn't answer.".into(), let_in: true }), "doesn't answer", 1),
    ] {
        let [(pc_app, mut pc, pc_dir), (app, mut laptop, dir)] = asked(let_in);
        pc_app.advance_clock(ARM_AFTER);
        pc_app.run_until_parked();
        pc.update(|w, _, cx| w.answer_computer(allow, cx));
        until(&app, &mut laptop, "the laptop never heard", |w| w.computers.adding.as_ref().is_some_and(|adding| adding.error.is_some()));
        let said = laptop.read(|w, _| w.computers.adding.as_ref().unwrap().error.clone().unwrap());
        assert!(said.contains(why), "{said}");
        if allow {
            until(&pc_app, &mut pc, "the PC never said why", |w| w.computers.question.as_ref().is_some_and(|question| question.error.is_some()));
            pc.update(|w, _, cx| w.answer_computer(false, cx));
        }
        assert!(pc.read(|w, _| w.computers.question.is_none() && !w.computer_shown()));
        assert!(Store::load(&dir).unwrap().computers.is_empty());
        assert_eq!(Store::load(&pc_dir).unwrap().allowed.len(), stays, "{why}");
        [dir, pc_dir].map(|dir| drop(std::fs::remove_dir_all(dir)));
    }
}

#[test]
fn this_computer_hides_by_itself_after_a_while() {
    let network = Pretend::default();
    let (app, mut pc, dir) = open("hides", &network, opened);
    pc.update(|w, _, cx| w.show_computer(true, cx));
    app.advance_clock(SHOWN_FOR - Duration::from_secs(1));
    app.run_until_parked();
    assert!(pc.read(|w, _| w.computer_shown()));
    app.advance_clock(Duration::from_secs(1));
    app.run_until_parked();
    assert!(pc.read(|w, _| !w.computer_shown()));
    let _ = std::fs::remove_dir_all(dir);
}

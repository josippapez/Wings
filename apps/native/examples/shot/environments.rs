//! Settings, Environments: a laptop that adds a PC, and the PC that is asked. The network and both computers are made up.
use super::*;
use std::sync::Arc;
use wings_computers::{
    link::{Door, Finder, Found},
    nearby::Pretend,
    pair::{Answer, Me, Opened},
    Computer, Family, Store,
};
use wings_native::workspace::computers::Outside;

const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f";

fn outside(network: &Pretend, pc: bool) -> Outside {
    Outside {
        network: Arc::new(network.clone()),
        can_let_in: pc,
        let_in: |_| Err("Windows couldn't install its SSH server. Add \"OpenSSH Server\" in Windows Settings, System, Optional features, then try again.".into()),
        shut_out: |_| Ok(()),
        check: |_, computer| if computer.name == "Gaming PC" { Ok(()) } else { Err(format!("{} isn't answering. Check that it's on, awake and on the same network as this computer.", computer.name)) },
        leave: |_, _, _| Ok(()),
    }
}

fn computer(id: &str, name: &str, os: &str, family: Family) -> Computer {
    let addresses = vec!["192.0.2.7".into()];
    Computer { id: id.into(), name: name.into(), os: os.into(), family, addresses, port: 22, user: "sam".into(), host_key: KEY.into(), start_in: None }
}

pub(super) fn environments(cx: &mut VisualTestAppContext, base: &Config, out: &Path) {
    let folder = std::env::temp_dir().join("wings-native-shot-computers");
    for width in [1000.0, 640.0] {
        for pc in [false, true] {
            let _ = std::fs::remove_dir_all(&folder);
            let mut config = base.clone();
            config.computers = Some(folder.clone());
            let network = Pretend::default();
            let handle = cx
                .open_offscreen_window(size(px(width), px(760.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
                .expect("open an offscreen window");
            let window: AnyWindowHandle = handle.into();
            settle(cx, window, Duration::from_secs(1));
            handle.update(cx, |w, window, cx| w.sample_environments(outside(&network, pc), window, cx)).unwrap();
            settle(cx, window, Duration::from_secs(1));
            let name = |state: &str| out.join(format!("environments-{}-{state}-{width}.png", if pc { "pc" } else { "laptop" }));
            if pc { asked(cx, window, &network, &name) } else { asks(cx, window, &network, &name) }
            if !pc {
                // Two computers added before, one of them off.
                let mut store = Store::load(&folder).unwrap();
                store.add(Computer { start_in: Some("C:\\Projects".into()), ..computer("a", "Gaming PC", "Windows 11", Family::Windows) });
                store.add(computer("b", "Studio", "macOS 27.2", Family::Mac));
                store.save().unwrap();
                let mut config = base.clone();
                config.computers = Some(folder.clone());
                let handle = cx
                    .open_offscreen_window(size(px(width), px(760.0)), move |window, cx| cx.new(|cx| Workspace::new(config, window, cx)))
                    .expect("open an offscreen window");
                settle(cx, handle.into(), Duration::from_secs(1));
                handle.update(cx, |w, window, cx| w.sample_environments(outside(&network, false), window, cx)).unwrap();
                settle(cx, handle.into(), Duration::from_secs(1));
                save(cx, handle.into(), &name("connected"));
                let _ = cx.update_window(handle.into(), |_, window, _| window.remove_window());
            }
            let _ = cx.update_window(window, |_, window, _| window.remove_window());
        }
    }
    let _ = std::fs::remove_dir_all(&folder);
}

/// The laptop: nothing yet, a PC on the network, its number, and a computer without Wings.
fn asks(cx: &mut VisualTestAppContext, window: AnyWindowHandle, network: &Pretend, name: &dyn Fn(&str) -> PathBuf) {
    save(cx, window, &name("empty"));
    let me = |id: &str, name: &str, os: &str| Me { id: id.into(), name: name.into(), os: os.into() };
    let pc = Door::new(Arc::new(network.clone()), me("pc", "Gaming PC", "Windows 11"), |_| {});
    let _other = Door::new(Arc::new(network.clone()), me("other", "OFFICE-PC", "Windows 10"), |_| {});
    let at = spot("add-computer");
    click(cx, window, at);
    settle(cx, window, Duration::from_secs(2));
    save(cx, window, &name("nearby"));
    let at = spot("connect:Gaming PC");
    click(cx, window, at);
    settle(cx, window, Duration::from_secs(2));
    save(cx, window, &name("number"));
    pc.working();
    settle(cx, window, Duration::from_secs(1));
    save(cx, window, &name("setting-up"));
    let addresses = vec!["192.0.2.7".into()];
    pc.answer(Answer::Opened(Opened { user: "sam".into(), port: 22, host_key: KEY.into(), os: "Windows 11".into(), family: Family::Windows, addresses }));
    settle(cx, window, Duration::from_secs(1));
    save(cx, window, &name("ready"));
    let at = spot("add-by-hand");
    click(cx, window, at);
    settle(cx, window, Duration::from_millis(500));
    save(cx, window, &name("by-hand"));
    let at = spot("by-hand:Mac");
    click(cx, window, at);
    settle(cx, window, Duration::from_millis(500));
    save(cx, window, &name("by-hand-mac"));
}

/// The PC: shown to others, asked, and with a setup that failed.
fn asked(cx: &mut VisualTestAppContext, window: AnyWindowHandle, network: &Pretend, name: &dyn Fn(&str) -> PathBuf) {
    let at = spot("show-computer");
    click(cx, window, at);
    settle(cx, window, Duration::from_secs(1));
    save(cx, window, &name("shown"));
    let (say, heard) = std::sync::mpsc::channel();
    let me = Me { id: "laptop".into(), name: "Sam’s MacBook Pro".into(), os: "macOS".into() };
    let finder = Finder::new(Arc::new(network.clone()), me, KEY.into(), move |found| drop(say.send(found)));
    while let Ok(found) = heard.recv_timeout(Duration::from_secs(5)) {
        match found {
            Found::List(list) if !list.is_empty() => finder.ask(&list[0].id),
            Found::Number(_) => break,
            _ => {}
        }
    }
    settle(cx, window, Duration::from_secs(2));
    save(cx, window, &name("asked"));
    let at = spot("computer-asks-allow");
    click(cx, window, at);
    settle(cx, window, Duration::from_secs(1));
    save(cx, window, &name("failed"));
}

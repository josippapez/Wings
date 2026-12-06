//! Session providers: who may list, call and hear them, what a call and a frame come to, and when the list is told.

use std::{
    sync::{Arc, mpsc},
    time::Duration,
};

use serde_json::{Value, json};

use crate::page::{
    plugin::{
        Access, PluginHost,
        testing::{Caller, FakeEnv, Frame, WAIT, plugin},
        tests::Root,
    },
    runtime::fake::{self, Cx, Guest},
};

/// A main that passes on the provider messages it hears: the list and the frames.
struct Hears(mpsc::Sender<(String, Value)>);

impl Guest for Hears {
    fn deliver(&mut self, _cx: &mut Cx<'_>, kind: &str, _id: u32, text: &str) {
        if matches!(kind, "providers" | "providerFrame") {
            let _ = self.0.send((kind.into(), serde_json::from_str(text).unwrap()));
        }
    }
}

/// A provider's main: `echo` answers what it was asked, `fail` fails, `silent` never answers.
struct Answers;

impl Guest for Answers {
    fn deliver(&mut self, cx: &mut Cx<'_>, kind: &str, token: u32, text: &str) {
        if kind != "providerCall" {
            return;
        }
        let call: Value = serde_json::from_str(text).unwrap();
        match call["method"].as_str().unwrap() {
            "echo" => drop(cx.call("providerDone", json!({ "token": token, "result": call }))),
            "fail" => drop(cx.call("providerDone", json!({ "token": token, "error": "boom" }))),
            _ => {}
        }
    }
}

struct World {
    env: Arc<FakeEnv>,
    root: Root,
}

/// A plugin that is running: its host and what its main heard.
struct Running {
    host: Arc<PluginHost>,
    heard: mpsc::Receiver<(String, Value)>,
}

impl Running {
    /// The next thing the main heard, which the test expects to come.
    fn next(&self) -> (String, Value) {
        self.heard.recv_timeout(WAIT).expect("the main to hear something")
    }

    /// Whether the main hears nothing more for a moment.
    fn hears_nothing(&self) -> bool {
        self.heard.recv_timeout(Duration::from_millis(300)).is_err()
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        Caller::start(&self.host).call(method, params)
    }
}

impl World {
    fn new() -> Self {
        Self { env: FakeEnv::new(), root: Root::new() }
    }

    /// Starts the plugin `id`, a provider of `claude` when `provider`, which may act as the chat when `chat`.
    fn start(&self, id: &str, provider: bool, chat: bool, answers: bool) -> Running {
        let contributes = if provider { json!({ "sessionProviders": [{ "id": "claude", "name": "Claude Code" }] }) } else { json!({}) };
        let plugin = plugin(json!({ "id": id, "permissions": { "sessionChat": chat }, "contributes": contributes }));
        let host = Arc::new(PluginHost::with_access(
            self.root.config(id),
            Access { plugin: plugin.clone(), builtin: false, env: self.env.clone() },
        ));
        let (sender, heard) = mpsc::channel();
        let source = fake::source("main", move || if answers { Box::new(Answers) } else { Box::new(Hears(sender.clone())) });
        host.start_main(&source, |_| {}).unwrap();
        self.env.running.add(&plugin, false, &host);
        Running { host, heard }
    }

    fn chat(&self) -> Running {
        self.start("chat", false, true, false)
    }

    fn agent(&self) -> Running {
        self.start("agent", true, false, true)
    }
}

fn frame(seq: u32) -> Value {
    json!({ "session": "s1", "seq": seq, "type": "turn.started" })
}

#[test]
fn a_plugin_without_the_chat_permission_is_refused_the_list_the_calls_and_the_frames() {
    let world = World::new();
    let agent = world.agent();
    // The provider itself declares a provider and holds no other permission, so it gets nothing of the chat's.
    assert_eq!(agent.call("providers", json!({})), Err("agent may not use session providers".into()));
    let call = json!({ "provider": "agent/claude", "method": "echo", "params": {} });
    assert_eq!(agent.call("callProvider", call.clone()), Err("agent may not use session providers".into()));
    // A plugin that holds only the other plugin permissions is refused the same.
    let other = world.start("tools", false, false, false);
    assert_eq!(other.call("callProvider", call), Err("tools may not use session providers".into()));
    // The chat hears the frame, and the plugin without the permission nothing, nor a change of the list.
    let chat = world.chat();
    assert_eq!(agent.call("sendFrame", json!({ "frame": frame(1) })), Ok(json!(null)));
    assert_eq!(chat.next().0, "providerFrame");
    world.env.running.remove("agent");
    assert_eq!(chat.next().0, "providers");
    assert!(other.hears_nothing());
}

#[test]
fn a_plugin_that_declares_no_provider_cannot_stream_a_frame() {
    let world = World::new();
    let agent = world.agent();
    let chat = world.chat();
    assert_eq!(
        chat.call("sendFrame", json!({ "frame": frame(1) })),
        Err("chat declares no session providers. Add contributes.sessionProviders to its manifest".into())
    );
    assert_eq!(agent.call("sendFrame", json!({ "provider": "codex", "frame": frame(1) })), Err("agent has no session provider codex".into()));
    assert!(chat.hears_nothing());
}

#[test]
fn a_call_reaches_the_named_provider_and_its_answer_comes_back() {
    let world = World::new();
    let (_agent, chat) = (world.agent(), world.chat());
    let answer = chat.call("callProvider", json!({ "provider": "agent/claude", "method": "echo", "params": { "limit": 5 } }));
    assert_eq!(answer, Ok(json!({ "provider": "claude", "method": "echo", "params": { "limit": 5 } })));
    // Params left out arrive as an empty object, and a provider's error comes back as a message.
    assert_eq!(
        chat.call("callProvider", json!({ "provider": "agent/claude", "method": "echo" })),
        Ok(json!({ "provider": "claude", "method": "echo", "params": {} }))
    );
    assert_eq!(chat.call("callProvider", json!({ "provider": "agent/claude", "method": "fail" })), Err("boom".into()));
}

#[test]
fn a_call_to_an_unknown_provider_fails_with_a_message() {
    let world = World::new();
    let (_agent, chat) = (world.agent(), world.chat());
    let call = |provider: &str| chat.call("callProvider", json!({ "provider": provider, "method": "echo" }));
    for provider in ["agent/codex", "nobody/claude"] {
        assert_eq!(call(provider), Err(format!("There is no session provider {provider}. Its plugin may be turned off or not installed.")), "{provider}");
    }
    for provider in ["claude", "/claude", "agent/", "agent/claude/x"] {
        assert_eq!(call(provider), Err(r#"callProvider takes a provider like "claude-code/claude""#.into()), "{provider}");
    }
    assert!(chat.call("callProvider", json!({ "provider": "agent/claude", "method": "Bad Method" })).unwrap_err().starts_with("callProvider takes a method"));
}

#[test]
fn a_provider_that_does_not_answer_times_out_with_a_message() {
    let world = World::new();
    world.env.running.set_provider_timeout(Duration::from_millis(200));
    let (_agent, chat) = (world.agent(), world.chat());
    let error = chat.call("callProvider", json!({ "provider": "agent/claude", "method": "silent" })).unwrap_err();
    assert_eq!(error, "agent/claude didn't answer in 0.2 seconds");
}

#[test]
fn frames_reach_the_chat_in_order_tagged_with_the_provider() {
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let streaming = Caller::start(&agent.host);
    for seq in 0..40 {
        assert_eq!(streaming.call("sendFrame", json!({ "frame": frame(seq) })), Ok(json!(null)));
    }
    for seq in 0..40 {
        assert_eq!(chat.next(), ("providerFrame".to_owned(), json!({ "provider": "agent/claude", "frame": frame(seq) })));
    }
    // A second chat hears them too.
    let second = world.start("chat-two", false, true, false);
    assert_eq!(streaming.call("sendFrame", json!({ "provider": "claude", "frame": frame(40) })), Ok(json!(null)));
    assert_eq!(chat.next().1["frame"]["seq"], 40);
    assert_eq!(second.next().1["frame"]["seq"], 40);
}

#[test]
fn a_bad_frame_is_refused_and_reaches_no_one() {
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let send = |frame: Value| agent.call("sendFrame", json!({ "frame": frame }));
    let shape = Err("A frame needs a session and a type, both text".to_owned());
    for not_object in [json!(null), json!("x"), json!([1]), json!(7)] {
        assert_eq!(send(not_object.clone()), Err("A frame is a JSON object".into()), "{not_object}");
    }
    assert_eq!(send(json!({ "type": "turn.started" })), shape);
    assert_eq!(send(json!({ "session": "s1" })), shape);
    assert_eq!(send(json!({ "session": 1, "type": "x" })), shape);
    assert_eq!(send(json!({ "session": "", "type": "x" })), shape);
    assert_eq!(send(json!({ "session": "s1", "type": "" })), shape);
    let big = json!({ "session": "s1", "type": "item.updated", "output": "x".repeat(4 * 1024 * 1024) });
    assert_eq!(send(big), Err("A frame is up to 4 MB of JSON".into()));
    // A large tool output under the limit goes through, and is the first the chat hears.
    let large = json!({ "session": "s1", "type": "item.updated", "output": "x".repeat(3 * 1024 * 1024) });
    assert_eq!(send(large.clone()), Ok(json!(null)));
    assert_eq!(chat.next().1["frame"], large);
    assert!(chat.hears_nothing());
}

#[test]
fn the_list_updates_when_a_provider_plugin_is_added_or_removed() {
    let world = World::new();
    let chat = world.chat();
    assert_eq!(chat.call("providers", json!({})), Ok(json!([])));
    let agent = world.agent();
    let listed = json!([{ "provider": "agent/claude", "plugin": "agent", "id": "claude", "name": "Claude Code" }]);
    assert_eq!(chat.next(), ("providers".to_owned(), listed.clone()));
    assert_eq!(chat.call("providers", json!({})), Ok(listed));
    // A plugin that provides nothing changes nothing, and removing the provider empties the list.
    let _other = world.start("tools", false, false, false);
    drop(agent);
    world.env.running.remove("agent");
    assert_eq!(chat.next(), ("providers".to_owned(), json!([])));
    assert!(chat.hears_nothing());
    assert_eq!(chat.call("providers", json!({})), Ok(json!([])));
}

/// A frame goes to the plugin's main and to no page, so a stream of them redraws nothing: a page of the chat is told nothing.
#[test]
fn frames_and_list_changes_go_to_the_main_and_never_to_a_page() {
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let (sender, page_heard) = mpsc::channel();
    let _page = Frame::start(&chat.host, &fake::source("page", move || Box::new(Hears(sender.clone()))));
    let streaming = Caller::start(&agent.host);
    for seq in 0..20 {
        assert_eq!(streaming.call("sendFrame", json!({ "frame": frame(seq) })), Ok(json!(null)));
    }
    world.env.running.remove("agent");
    for _ in 0..20 {
        assert_eq!(chat.next().0, "providerFrame");
    }
    assert_eq!(chat.next().0, "providers");
    assert!(page_heard.recv_timeout(Duration::from_millis(300)).is_err());
}

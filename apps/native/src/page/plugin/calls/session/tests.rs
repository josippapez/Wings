//! Session providers: who may list, call and hear them, what a call and a frame come to, and when the list is told.

use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use serde_json::{Value, json};

use crate::page::{
    plugin::{
        Access, PluginHost,
        testing::{Caller, FakeEnv, Frame, Heard, WAIT, call_from_main, plugin, show},
        tests::Root,
    },
    runtime::{
        Event, PageRuntime,
        fake::{self, Cx, Guest},
    },
};

/// A main that passes on the provider messages it hears: the list and the frames.
struct Hears(mpsc::Sender<(String, Value)>);

impl Guest for Hears {
    fn deliver(&mut self, _cx: &mut Cx<'_>, kind: &str, _id: u32, text: &str) {
        if matches!(kind, "providers" | "providerFrame" | "providerCall") {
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

/// What a plugin the world starts is: a provider of `claude`, which may act as the chat, answers what it is asked, or is
/// one of Wings' own.
#[derive(Default)]
struct Setup {
    provider: bool,
    chat: bool,
    answers: bool,
    builtin: bool,
}

impl World {
    fn new() -> Self {
        Self { env: FakeEnv::new(), root: Root::new() }
    }

    /// Starts the plugin `id` as `setup` says.
    fn start(&self, id: &str, setup: Setup) -> Running {
        let Setup { provider, chat, answers, builtin } = setup;
        let contributes = if provider { json!({ "sessionProviders": [{ "id": "claude", "name": "Claude Code" }] }) } else { json!({}) };
        let plugin = plugin(json!({ "id": id, "permissions": { "sessionChat": chat }, "contributes": contributes }));
        let host = Arc::new(PluginHost::with_access(
            self.root.config(id),
            Access { plugin: plugin.clone(), builtin, env: self.env.clone() },
        ));
        let (sender, heard) = mpsc::channel();
        let source = fake::source("main", move || if answers { Box::new(Answers) } else { Box::new(Hears(sender.clone())) });
        host.start_main(&source, |_| {}).unwrap();
        self.env.running.add(&plugin, builtin, &host);
        Running { host, heard }
    }

    fn chat(&self) -> Running {
        self.start("chat", Setup { chat: true, ..Setup::default() })
    }

    fn agent(&self) -> Running {
        self.start("agent", Setup { provider: true, answers: true, ..Setup::default() })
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
    let other = world.start("tools", Setup::default());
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
fn only_the_chat_opens_settings_at_a_plugin() {
    use crate::page::plugin::testing::Seen;
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    assert_eq!(agent.call("openPlugin", json!({ "plugin": "antigravity" })), Err("agent may not use session providers".into()));
    assert_eq!(chat.call("openPlugin", json!({ "plugin": "Not an id" })), Err("openPlugin takes a plugin id: lowercase letters, digits and dashes".into()));
    assert_eq!(chat.call("openPlugin", json!({ "plugin": "antigravity" })), Ok(json!(null)));
    assert_eq!(world.env.seen(), vec![Seen::OpenPlugin("antigravity".into())]);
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

/// Wings' own provider (a built-in integration plugin's, which writes to its CLI without a click) answers Wings' own chat
/// only: a chat from outside is refused its calls and its sessions, and still reaches an outside provider.
#[test]
fn only_wings_own_chat_drives_wings_own_provider() {
    let world = World::new();
    let _own = world.start("claude-code", Setup { provider: true, answers: true, builtin: true, ..Setup::default() });
    let _outside_provider = world.agent();
    let outside = world.chat();
    let call = json!({ "provider": "claude-code/claude", "method": "echo", "params": {} });
    let refused = Err("chat may not use claude-code/claude: only Wings' own chat drives Wings' own providers".to_owned());
    assert_eq!(outside.call("callProvider", call.clone()), refused);
    assert_eq!(Page::open(&outside.host).call("followSession", json!({ "provider": "claude-code/claude", "session": "k1" })), refused);
    assert!(outside.call("callProvider", json!({ "provider": "agent/claude", "method": "echo" })).is_ok());
    let own = world.start("chat", Setup { chat: true, builtin: true, ..Setup::default() });
    assert_eq!(own.call("callProvider", call), Ok(json!({ "provider": "claude", "method": "echo", "params": {} })));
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
    let second = world.start("chat-two", Setup { chat: true, ..Setup::default() });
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
    let _other = world.start("tools", Setup::default());
    drop(agent);
    world.env.running.remove("agent");
    assert_eq!(chat.next(), ("providers".to_owned(), json!([])));
    assert!(chat.hears_nothing());
    assert_eq!(chat.call("providers", json!({})), Ok(json!([])));
}

/// A frame goes to the plugin's main and to no page that doesn't follow its session, so a stream of them redraws nothing:
/// a page of the chat that follows nothing is told nothing.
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

fn frame_of(session: &str, seq: u32) -> Value {
    json!({ "session": session, "seq": seq, "type": "item.updated" })
}

/// A page that makes the calls a test asks for and passes on what they come to, and each batch of session frames it
/// hears. It renders once for each batch, as a page builds once for each message it gets.
struct Following {
    answers: mpsc::Sender<Result<Value, String>>,
    batches: mpsc::Sender<Vec<Value>>,
}

impl Guest for Following {
    fn event(&mut self, cx: &mut Cx<'_>, handler: &str, payload: &Value) {
        if handler == "call" {
            cx.call(payload["method"].as_str().unwrap(), payload["params"].clone());
        }
    }

    fn deliver(&mut self, cx: &mut Cx<'_>, kind: &str, _id: u32, text: &str) {
        match kind {
            "resolve" => drop(self.answers.send(Ok(serde_json::from_str(text).unwrap()))),
            "reject" => drop(self.answers.send(Err(text.into()))),
            "sessionFrames" => {
                let batch: Vec<Value> = serde_json::from_str(text).unwrap();
                show(cx, json!(batch.len()));
                let _ = self.batches.send(batch);
            }
            _ => {}
        }
    }
}

/// A `Following` page of a plugin: it runs while this is held, and closes when it is dropped.
struct Page {
    runtime: PageRuntime,
    answers: mpsc::Receiver<Result<Value, String>>,
    batches: mpsc::Receiver<Vec<Value>>,
    renders: mpsc::Receiver<()>,
}

impl Page {
    fn open(host: &PluginHost) -> Self {
        let (answer, answers) = mpsc::channel();
        let (batch, batches) = mpsc::channel();
        let (render, renders) = mpsc::channel();
        let source = fake::source("page", move || Box::new(Following { answers: answer.clone(), batches: batch.clone() }));
        let runtime = host
            .open_page(&source, move |event| {
                if matches!(event, Event::Tree(_)) {
                    let _ = render.send(());
                }
            })
            .unwrap();
        Self { runtime, answers, batches, renders }
    }

    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        assert!(self.runtime.dispatch("call", Some(&json!({ "method": method, "params": params }))));
        self.answers.recv_timeout(WAIT).expect("the page's call to be answered")
    }

    fn follow(&self, session: &str) -> Result<Value, String> {
        self.call("followSession", json!({ "provider": "agent/claude", "session": session }))
    }

    /// The next `count` frames the page heard, over as many batches as they came in, and how many batches that was.
    fn frames(&self, count: usize) -> (Vec<Value>, usize) {
        let (mut frames, mut batches) = (Vec::new(), 0);
        while frames.len() < count {
            frames.extend(self.batches.recv_timeout(WAIT).expect("the page to hear the session's frames"));
            batches += 1;
        }
        (frames, batches)
    }

    /// The `(session, seq)` of each of the next `count` frames the page heard.
    fn seqs(&self, count: usize) -> Vec<(String, u64)> {
        let frames = self.frames(count).0;
        frames.iter().map(|heard| (heard["frame"]["session"].as_str().unwrap().to_owned(), heard["frame"]["seq"].as_u64().unwrap())).collect()
    }

    /// Whether the page hears no more frames for a moment.
    fn hears_nothing(&self) -> bool {
        self.batches.recv_timeout(Duration::from_millis(300)).is_err()
    }
}

/// A page of the chat that follows a session gets that session's frames, in order, and no other's; a page that follows
/// nothing gets none, and main still hears every frame.
#[test]
fn a_page_that_follows_a_session_gets_its_frames_in_order_and_no_others() {
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let (following, idle) = (Page::open(&chat.host), Page::open(&chat.host));
    assert_eq!(following.follow("s1"), Ok(json!(null)));
    let streaming = Caller::start(&agent.host);
    let send = |session: &str, seq: u32| streaming.call("sendFrame", json!({ "frame": frame_of(session, seq) }));
    for seq in 0..20 {
        assert_eq!(send(if seq % 2 == 0 { "s1" } else { "s2" }, seq), Ok(json!(null)));
    }
    let s1: Vec<(String, u64)> = (0..20).step_by(2).map(|seq| ("s1".to_owned(), seq)).collect();
    assert_eq!(following.seqs(10), s1);
    for seq in 0..20 {
        assert_eq!(chat.next().1["frame"]["seq"], seq);
    }
    assert!(following.hears_nothing());
    assert!(idle.hears_nothing());
    // A page may follow several sessions, and stops following one without the others.
    assert_eq!(following.follow("s2"), Ok(json!(null)));
    assert_eq!(following.call("unfollowSession", json!({ "provider": "agent/claude", "session": "s1" })), Ok(json!(null)));
    assert_eq!(send("s1", 20), Ok(json!(null)));
    assert_eq!(send("s2", 21), Ok(json!(null)));
    assert_eq!(following.seqs(1), [("s2".to_owned(), 21_u64)]);
    assert!(following.hears_nothing());
}

/// A burst of frames builds a following page a few times, not once a frame: the frames that come within 33 ms of a batch
/// go together in the next one. Each frame as a message of its own would render the page 200 times.
#[test]
fn a_burst_of_frames_reaches_a_following_page_in_a_few_paced_batches() {
    const FRAMES: u32 = 200;
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let page = Page::open(&chat.host);
    assert_eq!(page.follow("s1"), Ok(json!(null)));
    let streaming = Caller::start(&agent.host);
    let started = Instant::now();
    for seq in 0..FRAMES {
        streaming.send("sendFrame", json!({ "frame": frame_of("s1", seq) }));
    }
    for _ in 0..FRAMES {
        assert_eq!(streaming.next(), Heard::Done(Ok(json!(null))));
    }
    let (frames, batches) = page.frames(FRAMES as usize);
    let elapsed = started.elapsed().as_millis() as usize;
    let seqs: Vec<u64> = frames.iter().map(|heard| heard["frame"]["seq"].as_u64().unwrap()).collect();
    assert_eq!(seqs, (0..FRAMES as u64).collect::<Vec<_>>());
    assert!(frames.iter().all(|heard| heard["provider"] == "agent/claude"));
    let renders = page.renders.try_iter().count();
    eprintln!("[measure] frames={FRAMES} renders={renders} elapsed_ms={elapsed}");
    assert_eq!(renders, batches);
    // One batch at once, then at most one every 33 ms, with one to spare for a tick that falls at the edge.
    assert!(renders <= elapsed / 33 + 2, "{renders} renders in {elapsed} ms");
    assert!(renders < FRAMES as usize, "{renders} renders for {FRAMES} frames");
}

#[test]
fn only_a_page_of_the_chat_follows_a_session() {
    let world = World::new();
    let (_agent, chat) = (world.agent(), world.chat());
    let tools = world.start("tools", Setup::default());
    let params = json!({ "provider": "agent/claude", "session": "s1" });
    assert_eq!(Page::open(&tools.host).call("followSession", params.clone()), Err("tools may not use session providers".into()));
    let page = Page::open(&chat.host);
    assert_eq!(page.call("followSession", json!({ "provider": "claude", "session": "s1" })), Err(r#"followSession takes a provider like "claude-code/claude""#.into()));
    assert_eq!(page.call("followSession", json!({ "provider": "agent/claude", "session": "" })), Err("followSession takes a session of 1 to 128 characters".into()));
    let main_only = "Only a page follows a session; main hears every frame already".to_owned();
    assert_eq!(call_from_main(&chat.host, "followSession", params.clone()), Err(main_only.clone()));
    assert_eq!(call_from_main(&chat.host, "unfollowSession", params), Err(main_only));
}

/// A session the last page that followed it stops following as it closes (its tab closed) is the provider's to let go of:
/// its main is called `release`. Not while another page still follows it.
#[test]
fn a_session_no_page_follows_once_its_page_closes_is_released_to_its_provider() {
    let world = World::new();
    let agent = world.start("agent", Setup { provider: true, ..Setup::default() });
    let chat = world.chat();
    let (first, second) = (Page::open(&chat.host), Page::open(&chat.host));
    assert_eq!(first.follow("s1"), Ok(json!(null)));
    assert_eq!(second.follow("s1"), Ok(json!(null)));
    drop(first);
    assert!(agent.hears_nothing(), "the other page still follows it");
    drop(second);
    let (kind, call) = agent.next();
    assert_eq!((kind.as_str(), &call["provider"], &call["method"], &call["params"]), ("providerCall", &json!("claude"), &json!("release"), &json!({ "session": "s1" })));
}

/// A chat that starts over in place stops following its session while its tab stays open: the provider is told to let go
/// of it as the last page that followed it stops, not before.
#[test]
fn a_session_the_last_page_unfollows_is_released_to_its_provider() {
    let world = World::new();
    let agent = world.start("agent", Setup { provider: true, ..Setup::default() });
    let chat = world.chat();
    let (first, second) = (Page::open(&chat.host), Page::open(&chat.host));
    let params = json!({ "provider": "agent/claude", "session": "s1" });
    assert_eq!(first.follow("s1"), Ok(json!(null)));
    assert_eq!(second.follow("s1"), Ok(json!(null)));
    assert_eq!(first.call("unfollowSession", params.clone()), Ok(json!(null)));
    assert!(agent.hears_nothing(), "the other page still follows it");
    assert_eq!(second.call("unfollowSession", params), Ok(json!(null)));
    let (kind, call) = agent.next();
    assert_eq!((kind.as_str(), &call["provider"], &call["method"], &call["params"]), ("providerCall", &json!("claude"), &json!("release"), &json!({ "session": "s1" })));
    assert!(agent.hears_nothing(), "released once");
}

/// A page that closes stops following: nothing waits for it, so a stream past what may wait for a page still goes.
#[test]
fn a_page_that_closes_stops_following() {
    let world = World::new();
    let (agent, chat) = (world.agent(), world.chat());
    let page = Page::open(&chat.host);
    assert_eq!(page.follow("s1"), Ok(json!(null)));
    let streaming = Caller::start(&agent.host);
    assert_eq!(streaming.call("sendFrame", json!({ "frame": frame_of("s1", 0) })), Ok(json!(null)));
    assert_eq!(page.seqs(1), [("s1".to_owned(), 0_u64)]);
    assert_eq!(chat.host.shared.follows.following(), 1);
    drop(page);
    assert_eq!(chat.host.shared.follows.following(), 0);
    // More than the 1,024 frames that may wait for one page.
    for seq in 1..=1100 {
        assert_eq!(streaming.call("sendFrame", json!({ "frame": frame_of("s1", seq) })), Ok(json!(null)), "frame {seq}");
    }
}

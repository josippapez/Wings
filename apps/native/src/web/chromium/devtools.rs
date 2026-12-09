//! A Chromium page's own DevTools channel, in this process: requests go in with `CefBrowserHost::SendDevToolsMessage`,
//! and answers and events come back to an observer CEF calls on the main thread (`AddDevToolsMessageObserver`). No port
//! and no pipe: nothing outside Wings reaches it. A cross-site frame runs in a process of its own, a target of its own
//! that the page's session attaches to (`Target.setAutoAttach` with `flatten`), and its messages go over this channel
//! too, named by their `sessionId`.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    rc::{Rc, Weak},
};

use cef::*;
use serde_json::{Value, json};

use super::page::Shared;

/// What hears the answer to one request: its `result`, or the protocol's error message.
pub type Answered = Box<dyn FnOnce(Result<Value, String>)>;

/// One page's channel, alive as long as its page: the observer goes with `registration`.
pub struct Channel {
    /// Hands Chromium a message: whether it took it.
    send: Rc<dyn Fn(&[u8]) -> bool>,
    _registration: Option<Registration>,
    next: Cell<u64>,
    asked: Rc<RefCell<HashMap<u64, Answered>>>,
}

impl Channel {
    /// Opens `browser`'s channel; what it hears goes to `page` (`Shared::devtools`).
    pub fn open(browser: &Browser, page: Weak<Shared>) -> Option<Self> {
        let host = browser.host()?;
        let registration = host.add_dev_tools_message_observer(Some(&mut PageDevTools::new(page)))?;
        let send = move |message: &[u8]| host.send_dev_tools_message(Some(message)) != 0;
        Some(Self { send: Rc::new(send), _registration: Some(registration), next: Cell::new(1), asked: Rc::default() })
    }

    /// A channel to no browser, whose messages `send` gets.
    #[cfg(test)]
    pub fn to(send: impl Fn(&[u8]) -> bool + 'static) -> Self {
        Self { send: Rc::new(send), _registration: None, next: Cell::new(1), asked: Rc::default() }
    }

    /// Asks `method` with `params` of the page, or of the frame target `session`, and `done` hears the answer. Sent now,
    /// or after CEF is done calling the observers (`hand`); one the channel is gone by then is never sent.
    pub fn ask(&self, session: Option<&str>, method: &str, params: Value, done: impl FnOnce(Result<Value, String>) + 'static) {
        let id = self.next.replace(self.next.get() + 1);
        // In before it is sent: Chromium answers some requests (the `Target` domain's) while it is being sent.
        self.asked.borrow_mut().insert(id, Box::new(done));
        let (send, asked, message) = (Rc::downgrade(&self.send), Rc::downgrade(&self.asked), request(id, method, params, session));
        hand(move || {
            let (Some(send), Some(asked)) = (send.upgrade(), asked.upgrade()) else { return };
            if !send(message.as_bytes()) {
                let done = asked.borrow_mut().remove(&id);
                if let Some(done) = done {
                    done(Err("Chromium's DevTools didn't take the request".into()));
                }
            }
        });
    }

    /// The answer to the request `id` came.
    pub fn answered(&self, id: u64, result: Result<Value, String>) {
        let done = self.asked.borrow_mut().remove(&id);
        if let Some(done) = done {
            done(result);
        }
    }
}

thread_local! {
    /// The one-off requests (`once`) waiting for their answer, with the observer that hears it.
    static ONCE: RefCell<HashMap<u64, (Registration, Answered)>> = RefCell::default();
    /// Their ids, far above any a page's channel reaches, as every observer of a browser hears every answer, and below
    /// 2^31: the protocol reads an id as a 32-bit int, and answers none above.
    static NEXT_ONCE: Cell<u64> = const { Cell::new(1 << 30) };
}

/// Asks `method` with `params` of `browser`'s page once, on its own observer, whether or not its page has a channel
/// (`Channel`): `done` hears the answer, on a turn of its own.
pub fn once(browser: &Browser, method: &str, params: Value, done: impl FnOnce(Result<Value, String>) + 'static) {
    let Some(host) = browser.host() else { return done(Err("The page has no browser".into())) };
    let id = NEXT_ONCE.replace(NEXT_ONCE.get() + 1);
    let Some(registration) = host.add_dev_tools_message_observer(Some(&mut Once::new(id))) else {
        return done(Err("Chromium's DevTools can't be heard".into()));
    };
    ONCE.with_borrow_mut(|once| once.insert(id, (registration, Box::new(done))));
    let message = request(id, method, params, None);
    hand(move || {
        if host.send_dev_tools_message(Some(message.as_bytes())) == 0
            && let Some((_, done)) = ONCE.with_borrow_mut(|once| once.remove(&id))
        {
            done(Err("Chromium's DevTools didn't take the request".into()));
        }
    });
}

thread_local! {
    /// How deep the main thread is in CEF's calls of the DevTools observers (`Hearing`).
    static HEARING: Cell<u32> = const { Cell::new(0) };
    /// The sends held until CEF is done calling them, in the order they were made (`hand`).
    static HELD: RefCell<VecDeque<Box<dyn FnOnce()>>> = RefCell::default();
}

/// Sends a message with `send` now or, while CEF calls the DevTools observers, on the main thread's next turn. CEF hands
/// the observers what Chromium answers while the message is being sent, and in Chromium 158 that, while they still hear
/// another, fails a check (`observer_list.h`) and uses freed memory a moment later. One sent before the held ones go waits
/// behind them.
fn hand(send: impl FnOnce() + 'static) {
    if HEARING.get() == 0 && HELD.with_borrow(VecDeque::is_empty) {
        return send();
    }
    let first = HELD.with_borrow_mut(|held| {
        held.push_back(Box::new(send));
        held.len() == 1
    });
    if first {
        on_next_turn(flush);
    }
}

/// Sends the held ones, in order, and those held while they go.
fn flush() {
    while let Some(send) = HELD.with_borrow_mut(VecDeque::pop_front) {
        send();
    }
}

#[cfg(not(test))]
fn on_next_turn(flush: fn()) {
    super::next_turn(flush);
}

/// Kept for the test to run as the next turn: nothing turns a test thread's main queue.
#[cfg(test)]
fn on_next_turn(flush: fn()) {
    tests::TURN.with_borrow_mut(|turn| turn.push(flush));
}

/// CEF calls a DevTools observer while it lives: what is sent meanwhile is held (`hand`).
struct Hearing;

impl Hearing {
    fn new() -> Self {
        HEARING.set(HEARING.get() + 1);
        Self
    }
}

impl Drop for Hearing {
    fn drop(&mut self) {
        HEARING.set(HEARING.get() - 1);
    }
}

/// A request as the protocol writes it, sent to the target of `session` (the page's own for none).
pub fn request(id: u64, method: &str, params: Value, session: Option<&str>) -> String {
    let mut message = json!({ "id": id, "method": method, "params": params });
    if let Some(session) = session {
        message["sessionId"] = json!(session);
    }
    message.to_string()
}

/// What came over the channel.
#[derive(Debug, PartialEq)]
pub enum Incoming {
    /// The answer to the request `id`.
    Answer { id: u64, result: Result<Value, String> },
    /// An event, of the page's own session or of the frame target `session`.
    Event { method: String, params: Value, session: Option<String> },
}

/// The events a page follows (`Shared::devtools`): any other is left unread. The `Network` events, which come for every
/// request, are handed on unread to a thread of their own (`net::EVENTS`), and the page never hears of them.
const FOLLOWED: [&str; 13] = [
    "Runtime.executionContextCreated",
    "Runtime.executionContextDestroyed",
    "Runtime.executionContextsCleared",
    "Runtime.bindingCalled",
    "Target.attachedToTarget",
    "Target.detachedFromTarget",
    "Page.screencastFrame",
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    // Only while a `styles` command reads them (`agent::styles`).
    "CSS.styleSheetAdded",
    // Only while a `mock` command has fake responses in force (`agent::mock`), each waiting for its answer.
    "Fetch.requestPaused",
    // Only while a `logpoints` command has some in force (`agent::logpoints`).
    "Debugger.scriptParsed",
    "Debugger.paused",
];

/// A part of a memory snapshot, about a megabyte, handed on unread to the thread that writes it (`agent::feed_heap`).
const HEAP_CHUNK: &[u8] = b"HeapProfiler.addHeapSnapshotChunk";

/// The name of the event `message` is, read from its first bytes, before any of it is parsed: none for an answer, or for
/// one written another way than Chromium writes it.
pub fn event_name(message: &[u8]) -> Option<&[u8]> {
    let rest = message.strip_prefix(b"{\"method\":\"")?;
    Some(&rest[..rest.iter().position(|byte| *byte == b'"')?])
}

/// Reads one message, or none for an event no page follows (by its first bytes, before any is parsed) or what isn't a
/// message of the protocol.
pub fn parse(message: &[u8]) -> Option<Incoming> {
    if event_name(message).is_some_and(|name| !FOLLOWED.iter().any(|followed| followed.as_bytes() == name)) {
        return None;
    }
    let mut message: Value = serde_json::from_slice(message).ok()?;
    if let Some(id) = message["id"].as_u64() {
        let result = match message.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or("Chromium refused").to_owned()),
            None => Ok(message["result"].take()),
        };
        return Some(Incoming::Answer { id, result });
    }
    let method = message["method"].as_str()?.to_owned();
    if !FOLLOWED.contains(&method.as_str()) {
        return None;
    }
    let session = message["sessionId"].as_str().map(str::to_owned);
    Some(Incoming::Event { method, params: message["params"].take(), session })
}

wrap_dev_tools_message_observer! {
    struct PageDevTools {
        page: Weak<Shared>,
    }

    impl DevToolsMessageObserver {
        /// Every message is read here, so CEF parses none of them again.
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> ::std::os::raw::c_int {
            let _hearing = Hearing::new();
            let Some(page) = self.page.upgrade() else { return 1 };
            if let Some(message) = message {
                if event_name(message).is_some_and(|name| super::net::EVENTS.iter().any(|event| event.as_bytes() == name)) {
                    super::agent::feed_net(&page, message);
                } else if event_name(message) == Some(HEAP_CHUNK) {
                    super::agent::feed_heap(&page, message);
                } else if let Some(incoming) = parse(message) {
                    page.devtools(incoming);
                }
            }
            1
        }
    }
}

wrap_dev_tools_message_observer! {
    struct Once {
        id: u64,
    }

    impl DevToolsMessageObserver {
        fn on_dev_tools_message(&self, _browser: Option<&mut Browser>, message: Option<&[u8]>) -> ::std::os::raw::c_int {
            let _hearing = Hearing::new();
            if let Some(Incoming::Answer { id, result }) = message.and_then(parse).filter(|incoming| matches!(incoming, Incoming::Answer { id, .. } if *id == self.id))
                && let Some((registration, done)) = ONCE.with_borrow_mut(|once| once.remove(&id))
            {
                // Its observer goes after CEF is done calling it.
                super::next_turn(move || {
                    drop(registration);
                    done(result);
                });
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    thread_local! {
        /// What waits for the main thread's next turn (`on_next_turn`).
        pub static TURN: RefCell<Vec<fn()>> = RefCell::default();
    }

    fn next_turn() {
        for then in TURN.take() {
            then();
        }
    }

    /// A channel whose sent messages' methods `sent` has, which takes them as `takes` says.
    fn recorded(takes: bool) -> (Channel, Rc<RefCell<Vec<String>>>) {
        let sent: Rc<RefCell<Vec<String>>> = Rc::default();
        let into = sent.clone();
        let channel = Channel::to(move |message| {
            let message: Value = serde_json::from_slice(message).unwrap();
            into.borrow_mut().push(message["method"].as_str().unwrap().to_owned());
            takes
        });
        (channel, sent)
    }

    /// Wings crashed in Chromium 158 a moment after a paused request's fake response was sent while CEF called the
    /// observers, as an `observer_list.h` check failed.
    #[test]
    fn what_is_sent_while_an_observer_hears_goes_on_the_next_turn_in_order() {
        let (channel, sent) = recorded(true);
        channel.ask(None, "Page.enable", json!({}), |_| {});
        assert_eq!(*sent.borrow(), ["Page.enable"], "sent at once");
        {
            let _hearing = Hearing::new();
            channel.ask(None, "Fetch.fulfillRequest", json!({}), |_| {});
            channel.ask(None, "Page.screencastFrameAck", json!({}), |_| {});
            assert_eq!(*sent.borrow(), ["Page.enable"], "held while an observer hears");
        }
        // Heard, before the next turn: it goes behind the held ones.
        channel.ask(None, "Debugger.resume", json!({}), |_| {});
        assert_eq!(*sent.borrow(), ["Page.enable"]);
        next_turn();
        assert_eq!(*sent.borrow(), ["Page.enable", "Fetch.fulfillRequest", "Page.screencastFrameAck", "Debugger.resume"]);
        channel.ask(None, "Page.disable", json!({}), |_| {});
        assert_eq!(sent.borrow().len(), 5, "sent at once again");
    }

    #[test]
    fn a_held_send_chromium_doesnt_take_is_answered_with_an_error() {
        let (channel, _) = recorded(false);
        let answer: Rc<RefCell<Option<Result<Value, String>>>> = Rc::default();
        let into = answer.clone();
        {
            let _hearing = Hearing::new();
            channel.ask(None, "Fetch.continueRequest", json!({}), move |result| *into.borrow_mut() = Some(result));
        }
        assert_eq!(*answer.borrow(), None);
        next_turn();
        assert_eq!(*answer.borrow(), Some(Err("Chromium's DevTools didn't take the request".into())));
    }

    #[test]
    fn a_request_names_its_frames_session_only_when_it_has_one() {
        let page: Value = serde_json::from_str(&request(3, "Runtime.evaluate", json!({ "expression": "1" }), None)).unwrap();
        assert_eq!(page, json!({ "id": 3, "method": "Runtime.evaluate", "params": { "expression": "1" } }));
        let frame: Value = serde_json::from_str(&request(4, "Runtime.runIfWaitingForDebugger", json!({}), Some("F1"))).unwrap();
        assert_eq!(frame["sessionId"], "F1");
    }

    #[test]
    fn answers_and_followed_events_are_read_and_a_busy_consoles_lines_are_left_unread() {
        assert_eq!(parse(br#"{"id":7,"result":{"data":"x"}}"#), Some(Incoming::Answer { id: 7, result: Ok(json!({ "data": "x" })) }));
        assert_eq!(
            parse(br#"{"id":8,"error":{"code":-32000,"message":"Cannot find context with specified id"}}"#),
            Some(Incoming::Answer { id: 8, result: Err("Cannot find context with specified id".into()) })
        );
        assert_eq!(
            parse(br#"{"method":"Runtime.bindingCalled","params":{"name":"wingsGuard"},"sessionId":"F1"}"#),
            Some(Incoming::Event { method: "Runtime.bindingCalled".into(), params: json!({ "name": "wingsGuard" }), session: Some("F1".into()) })
        );
        assert_eq!(parse(br#"{"method":"Log.entryAdded","params":{"entry":{}}}"#), None);
        // A console call and an exception are followed; a request's events are handed on whole and never parsed here.
        assert!(matches!(parse(br#"{"method":"Runtime.consoleAPICalled","params":{"args":[]}}"#), Some(Incoming::Event { .. })));
        assert!(matches!(parse(br#"{"method":"Runtime.exceptionThrown","params":{}}"#), Some(Incoming::Event { .. })));
        // A request paused for a fake response waits until the page answers it.
        assert!(matches!(parse(br#"{"method":"Fetch.requestPaused","params":{"requestId":"interception-job-1.0"}}"#), Some(Incoming::Event { .. })));
        // A script logpoints may be in, and a pause that nothing may leave the page in.
        for event in ["Debugger.scriptParsed", "Debugger.paused"] {
            assert!(matches!(parse(format!(r#"{{"method":"{event}","params":{{}}}}"#).as_bytes()), Some(Incoming::Event { .. })), "{event}");
        }
        // A part of a memory snapshot is never parsed here.
        let chunk = br#"{"method":"HeapProfiler.addHeapSnapshotChunk","params":{"chunk":"{"}}"#;
        assert_eq!((event_name(chunk), parse(chunk)), (Some(HEAP_CHUNK), None));
        assert_eq!(parse(br#"{"method":"Network.requestWillBeSent","params":{"requestId":"1"}}"#), None);
        for event in super::super::net::EVENTS {
            assert_eq!(event_name(format!(r#"{{"method":"{event}","params":{{}}}}"#).as_bytes()), Some(event.as_bytes()));
        }
        // Written another way, it is still left unread once parsed.
        assert_eq!(parse(br#"{ "method": "Page.lifecycleEvent", "params": {} }"#), None);
        assert_eq!(parse(b"not json"), None);
    }
}

//! The DevTools protocol's calls about extensions (`Extensions.loadUnpacked`, `Extensions.uninstall`, and
//! `Target.getBrowserContexts`' default) act on Chromium's last used profile, read from Local State's `profile.last_used`
//! as each is handled (`ProfileManager::GetLastUsedProfileIfLoaded`), and none of them names a browser context
//! (Chromium 158's `Extensions.pdl`). Chrome moves that profile to the one of each window activated, a page of any
//! plugin's. So these calls go one at a time (`Queue`): the profile each is for is named (`Wire::pin`), it is sent, and
//! the next waits for its answer. Every change of the profile while one is out is heard (`Queue::moved`, from CEF's
//! observer of the preference), so a call that may have acted on another profile is known, and an extension that may have
//! landed in one that mustn't have it is taken out there and loaded again where it belongs (`Queue::load`).

use std::{cell::RefCell, collections::VecDeque, rc::Rc};

use serde_json::{Value, json};

pub type Answer = Result<Value, String>;

/// How a call reaches Chromium: naming the last used profile, and sending a request to the browser target, whose answer
/// `done` hears.
pub trait Wire {
    fn pin(&self, name: &str) -> bool;
    fn send(&self, method: &str, params: Value, done: Box<dyn FnOnce(Answer)>);
}

/// Whether the profile named first (its folder's name) should hold the extension Chromium knows by the second.
pub type Holds = Rc<dyn Fn(&str, &str) -> bool>;

/// What `done` hears: the answer, and the other profiles named while the call was out, on which it may have acted.
type Done = Box<dyn FnOnce(Answer, Vec<String>)>;

struct Job {
    name: String,
    method: String,
    params: Value,
    done: Done,
}

#[derive(Default)]
struct State {
    waiting: VecDeque<Job>,
    /// The profile of the call out, and the others named since it was pinned.
    out: Option<(String, Vec<String>)>,
    /// A call's `done` runs: what it asks first goes ahead of the rest, in the order asked, before the next starts.
    answering: bool,
    first: usize,
}

/// The calls about extensions, one at a time.
#[derive(Clone)]
pub struct Queue {
    wire: Rc<dyn Wire>,
    state: Rc<RefCell<State>>,
}

impl Queue {
    pub fn new(wire: Rc<dyn Wire>) -> Self {
        Self { wire, state: Rc::default() }
    }

    /// Asks `method` with `params` of the profile named `name`, after every call asked before.
    pub fn ask(&self, name: &str, method: &str, params: Value, done: impl FnOnce(Answer, Vec<String>) + 'static) {
        let job = Job { name: name.to_owned(), method: method.to_owned(), params, done: Box::new(done) };
        self.state.borrow_mut().waiting.push_back(job);
        self.next();
    }

    /// `ask`, from a call's `done`, ahead of those waiting.
    fn ask_first(&self, name: &str, method: &str, params: Value, done: impl FnOnce(Answer, Vec<String>) + 'static) {
        let job = Job { name: name.to_owned(), method: method.to_owned(), params, done: Box::new(done) };
        {
            let mut state = self.state.borrow_mut();
            let at = state.first.min(state.waiting.len());
            state.waiting.insert(at, job);
            state.first = at + 1;
        }
        self.next();
    }

    /// Chromium's last used profile is `now`: while a call is out for another, that call may act on `now`.
    pub fn moved(&self, now: &str) {
        if let Some((name, seen)) = self.state.borrow_mut().out.as_mut()
            && name != now
            && !seen.iter().any(|seen| seen == now)
        {
            seen.push(now.to_owned());
        }
    }

    fn next(&self) {
        let job = {
            let mut state = self.state.borrow_mut();
            if state.out.is_some() || state.answering {
                return;
            }
            let Some(job) = state.waiting.pop_front() else { return };
            state.out = Some((job.name.clone(), Vec::new()));
            job
        };
        // Naming it tells `moved` of the name itself, which isn't another.
        if !self.wire.pin(&job.name) {
            return self.answer(job.done, Err("Chromium can't load extensions in this page's profile".into()));
        }
        let (me, done) = (self.clone(), job.done);
        self.wire.send(&job.method, job.params, Box::new(move |answer| me.answer(done, answer)));
    }

    fn answer(&self, done: Done, answer: Answer) {
        let seen = {
            let mut state = self.state.borrow_mut();
            state.answering = true;
            state.first = 0;
            state.out.take().map(|(_, seen)| seen).unwrap_or_default()
        };
        done(answer, seen);
        self.state.borrow_mut().answering = false;
        self.next();
    }

    /// Loads the extension in the folder `path` into the profile named `name`; `done` hears Chromium's id of it. When the
    /// profile moved as it loaded, it may have landed in another: it is taken out of each other named that mustn't hold it
    /// (`holds`), and loaded again in `name` once. Moved again, it is taken out of `name` too, and `done` hears why.
    pub fn load(&self, name: &str, path: &str, holds: Holds, done: impl FnOnce(Result<String, String>) + 'static) {
        self.load_once(name.to_owned(), path.to_owned(), holds, false, Box::new(done));
    }

    fn load_once(&self, name: String, path: String, holds: Holds, again: bool, done: Box<dyn FnOnce(Result<String, String>)>) {
        let me = self.clone();
        let (asked, params) = (name.clone(), json!({ "path": path }));
        let then = move |answer: Answer, seen: Vec<String>| {
            let id = answer.as_ref().ok().and_then(|result| result["id"].as_str()).map(str::to_owned);
            if seen.is_empty() {
                return done(answer.and_then(|_| id.ok_or_else(|| "Chromium didn't say which extension it loaded".to_owned())));
            }
            eprintln!("[chromium] Chromium's profile moved to {} as an extension loaded in {name}", seen.join(", "));
            if let Some(id) = &id {
                for other in seen.iter().filter(|other| !holds(other, id)) {
                    me.take_out(other, id);
                }
            }
            if !again {
                return me.load_once(name, path, holds, true, done);
            }
            if let Some(id) = &id
                && !holds(&name, id)
            {
                me.take_out(&name, id);
            }
            done(Err("Chromium's profile moved twice as the extension loaded".into()))
        };
        match again {
            true => self.ask_first(&asked, "Extensions.loadUnpacked", params, then),
            false => self.ask(&asked, "Extensions.loadUnpacked", params, then),
        }
    }

    /// An extension that may have landed in the profile named `name`, which mustn't hold it, goes from it.
    fn take_out(&self, name: &str, chrome: &str) {
        eprintln!("[chromium] taking an extension out of {name}, where it mustn't be: {chrome}");
        self.uninstall_once(name.to_owned(), chrome.to_owned(), 1, Box::new(|_| {}));
    }

    /// Uninstalls the extension Chromium knows as `chrome` from the profile named `name`. When the profile moved as it was
    /// asked, it may have gone from another instead: it is asked again in `name`, up to `UNINSTALL_TRIES` times.
    pub fn uninstall(&self, name: &str, chrome: &str, done: impl FnOnce(Result<(), String>) + 'static) {
        self.uninstall_once(name.to_owned(), chrome.to_owned(), 0, Box::new(done));
    }

    fn uninstall_once(&self, name: String, chrome: String, tried: u8, done: Box<dyn FnOnce(Result<(), String>)>) {
        let me = self.clone();
        let asked = name.clone();
        let params = json!({ "id": chrome });
        let then = move |answer: Answer, seen: Vec<String>| {
            if seen.is_empty() {
                return done(answer.map(drop));
            }
            eprintln!("[chromium] Chromium's profile moved to {} as an extension was uninstalled from {name}: {chrome}", seen.join(", "));
            if tried + 1 < UNINSTALL_TRIES {
                return me.uninstall_once(name, chrome, tried + 1, done);
            }
            eprintln!("[chromium] an extension may still be in {name}: {chrome}");
            done(Err("Chromium's profile kept moving as the extension was uninstalled".into()))
        };
        match tried {
            0 => self.ask(&asked, "Extensions.uninstall", params, then),
            _ => self.ask_first(&asked, "Extensions.uninstall", params, then),
        }
    }
}

/// How many times an uninstall is asked while Chromium's profile moves under it: each move needs a window activated in
/// the few milliseconds the call is out.
const UNINSTALL_TRIES: u8 = 3;

/// The queue of Chromium's calls about extensions.
pub fn queue() -> Queue {
    QUEUE.with(Queue::clone)
}

thread_local! {
    static QUEUE: Queue = Queue::new(Rc::new(Cef));
}

/// The wire to the running Chromium: `runtime::pin_name`, and the browser target's DevTools pipe.
struct Cef;

impl Wire for Cef {
    fn pin(&self, name: &str) -> bool {
        super::runtime::pin_name(name)
    }

    fn send(&self, method: &str, params: Value, done: Box<dyn FnOnce(Answer)>) {
        super::extensions::ask(method, params, done);
    }
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        collections::{BTreeMap, BTreeSet},
        rc::Rc,
    };

    use serde_json::{Value, json};

    use super::*;

    /// Chromium as the protocol sees it: the last used profile, the extensions each profile holds, the calls sent and
    /// their answers waiting, and a window to activate as the next call is handled.
    #[derive(Default)]
    struct Fake {
        last_used: RefCell<String>,
        held: RefCell<BTreeMap<String, BTreeSet<String>>>,
        sent: RefCell<Vec<String>>,
        waiting: RefCell<VecDeque<(String, Value, Box<dyn FnOnce(Answer)>)>>,
        out_most: Cell<usize>,
        /// The profile whose window activates as each next call is handled, if any.
        activate: RefCell<VecDeque<Option<String>>>,
        queue: RefCell<Option<Queue>>,
    }

    impl Fake {
        fn moved(&self, name: &str) {
            *self.last_used.borrow_mut() = name.to_owned();
            if let Some(queue) = self.queue.borrow().clone() {
                queue.moved(name);
            }
        }

        /// Chromium handles the oldest call: a window activated first, when one is due, then it acts on the last used profile.
        fn handle(&self) -> bool {
            let Some((method, params, done)) = self.waiting.borrow_mut().pop_front() else { return false };
            if let Some(Some(window)) = self.activate.borrow_mut().pop_front() {
                self.moved(&window);
            }
            let profile = self.last_used.borrow().clone();
            let id = params["id"].as_str().map(str::to_owned).unwrap_or_else(|| params["path"].as_str().unwrap_or_default().replace('/', ""));
            let answer = match method.as_str() {
                "Extensions.loadUnpacked" => {
                    self.held.borrow_mut().entry(profile).or_default().insert(id.clone());
                    Ok(json!({ "id": id }))
                }
                _ => match self.held.borrow_mut().entry(profile).or_default().remove(&id) {
                    true => Ok(json!({})),
                    false => Err("Uninstall failed. Reason: could not find extension.".into()),
                },
            };
            done(answer);
            true
        }

        fn handle_all(&self) {
            while self.handle() {}
        }

        fn held(&self, name: &str) -> Vec<String> {
            self.held.borrow().get(name).map(|held| held.iter().cloned().collect()).unwrap_or_default()
        }
    }

    struct FakeWire(Rc<Fake>);

    impl Wire for FakeWire {
        fn pin(&self, name: &str) -> bool {
            self.0.sent.borrow_mut().push(format!("pin {name}"));
            self.0.moved(name);
            true
        }

        fn send(&self, method: &str, params: Value, done: Box<dyn FnOnce(Answer)>) {
            self.0.sent.borrow_mut().push(format!("{method} {}", params["path"].as_str().or(params["id"].as_str()).unwrap_or_default()));
            self.0.waiting.borrow_mut().push_back((method.to_owned(), params, done));
            self.0.out_most.set(self.0.out_most.get().max(self.0.waiting.borrow().len()));
        }
    }

    fn chromium() -> (Rc<Fake>, Queue) {
        let fake = Rc::new(Fake::default());
        let queue = Queue::new(Rc::new(FakeWire(fake.clone())));
        *fake.queue.borrow_mut() = Some(queue.clone());
        (fake, queue)
    }

    fn nowhere() -> Holds {
        Rc::new(|_, _| false)
    }

    /// Two loads asked at once, for two profiles, go one after the other: the second profile is named only once the first
    /// answered, so each lands where it was asked.
    #[test]
    fn two_loads_for_two_profiles_never_are_out_at_once() {
        let (fake, queue) = chromium();
        let loaded = Rc::new(RefCell::new(Vec::new()));
        for (name, path) in [("claude-chat.c~work", "/vault"), ("Default", "/reader")] {
            let loaded = loaded.clone();
            queue.load(name, path, nowhere(), move |id| loaded.borrow_mut().push(id));
        }
        assert_eq!(*fake.sent.borrow(), ["pin claude-chat.c~work", "Extensions.loadUnpacked /vault"], "the second waits");
        fake.handle_all();
        assert_eq!(fake.out_most.get(), 1);
        assert_eq!(*fake.sent.borrow(), ["pin claude-chat.c~work", "Extensions.loadUnpacked /vault", "pin Default", "Extensions.loadUnpacked /reader"]);
        assert_eq!(*loaded.borrow(), [Ok("vault".to_owned()), Ok("reader".to_owned())]);
        assert_eq!((fake.held("claude-chat.c~work"), fake.held("Default")), (vec!["vault".to_owned()], vec!["reader".to_owned()]));
    }

    /// A window of another plugin's page activates as Bitwarden loads for an artifact's partition: Chromium loads it in
    /// that plugin's profile, which mustn't have it. It is taken out there and loaded again where it was asked, and
    /// nothing of it stays in the other.
    #[test]
    fn a_load_that_landed_in_another_profile_is_taken_out_there_and_loaded_again() {
        let (fake, queue) = chromium();
        fake.activate.borrow_mut().push_back(Some("notes.n".into()));
        let loaded = Rc::new(RefCell::new(None));
        let heard = loaded.clone();
        queue.load("claude-chat.c~work", "/vault", nowhere(), move |id| *heard.borrow_mut() = Some(id));
        fake.handle_all();
        assert_eq!(
            *fake.sent.borrow(),
            ["pin claude-chat.c~work", "Extensions.loadUnpacked /vault", "pin notes.n", "Extensions.uninstall vault", "pin claude-chat.c~work", "Extensions.loadUnpacked /vault"],
        );
        assert_eq!(*loaded.borrow(), Some(Ok("vault".to_owned())));
        assert_eq!(fake.held("claude-chat.c~work"), ["vault"]);
        assert!(fake.held("notes.n").is_empty(), "nothing stays in a profile without the permission");
    }

    /// Moved again as it loads the second time, it is taken out of every profile named, its own too, and the load fails:
    /// none of the Browser's extensions stays where it wasn't asked. A profile that holds it already keeps it.
    #[test]
    fn a_load_moved_twice_leaves_it_in_no_profile_that_mustnt_hold_it() {
        let (fake, queue) = chromium();
        fake.held.borrow_mut().insert("Default".into(), BTreeSet::from(["vault".to_owned()]));
        // The load, the uninstall in the other plugin's profile, then the second load, which moves to the Browser's.
        fake.activate.borrow_mut().extend([Some("notes.n".to_owned()), None, Some("Default".to_owned())]);
        let holds: Holds = Rc::new(|name, id| name == "Default" && id == "vault");
        let loaded = Rc::new(RefCell::new(None));
        let heard = loaded.clone();
        queue.load("claude-chat.c~work", "/vault", holds, move |id| *heard.borrow_mut() = Some(id));
        fake.handle_all();
        assert!(loaded.borrow().as_ref().is_some_and(Result::is_err), "{:?}", fake.sent.borrow());
        assert!(fake.held("notes.n").is_empty(), "{:?}", fake.sent.borrow());
        assert!(fake.held("claude-chat.c~work").is_empty(), "{:?}", fake.sent.borrow());
        assert_eq!(fake.held("Default"), ["vault"], "the Browser keeps its own");
    }

    /// An uninstall the profile moved under is asked again in its own profile, so it never stays where it was taken out of.
    #[test]
    fn an_uninstall_that_may_have_acted_elsewhere_is_asked_again() {
        let (fake, queue) = chromium();
        fake.held.borrow_mut().insert("claude-chat.c~work".into(), BTreeSet::from(["vault".to_owned()]));
        fake.activate.borrow_mut().push_back(Some("notes.n".into()));
        let done = Rc::new(Cell::new(false));
        let heard = done.clone();
        queue.uninstall("claude-chat.c~work", "vault", move |result| heard.set(result.is_ok()));
        fake.handle_all();
        assert!(done.get());
        assert!(fake.held("claude-chat.c~work").is_empty());
    }
}

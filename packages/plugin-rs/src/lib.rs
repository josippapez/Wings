//! A Wings plugin written in Rust and built to `wasm32-unknown-unknown`: its main, which only runs, and its pages. The
//! native app runs each as a module, and draws the tree a page renders with its own controls
//! (`apps/native/src/page/runtime/wasm.rs` has the imports and exports this file is the other side of).
//!
//! A main defines `start`, and there sets up what it listens to (`host`, `messages`, `tools`, `poll`). A page does
//! the same and calls `run`. It keeps its state where it likes, gives `run` a function that builds the page from it, and changes the state
//! in handlers and tasks. The page is built again after every turn (an event, an answer, a timer), and sent to the
//! app when it differs from the last one.

pub mod approvals;
pub mod azure;
pub mod cache;
pub mod cli;
pub mod diff;
pub mod downloads;
pub mod format;
pub mod git;
pub mod github;
pub mod hooks;
pub mod host;
pub mod local_time;
pub mod markdown;
pub mod messages;
pub mod pace;
pub mod pages;
pub mod paths;
pub mod poll;
pub mod remote;
pub mod sessions;
pub mod session_provider;
pub mod settings;
pub mod task;
pub mod tools;
pub mod ui;

use serde_json::Value;
use std::cell::RefCell;

thread_local! {
    static VIEW: RefCell<Option<fn() -> Vec<ui::Node>>> = const { RefCell::new(None) };
    static LAST: RefCell<String> = const { RefCell::new(String::new()) };
    /// Set while a build of the page waits for `OUTPUT_FRAME_MS` to pass.
    static BUILD_WAITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How often lines a program prints build the page, at most: 30 times a second, as the app's spinners step. A streaming
/// agent prints dozens of lines a second, and each build makes and sends the whole page.
const OUTPUT_FRAME_MS: u32 = 33;

/// Shows what `view` builds as the page. Call it once, from `start`.
pub fn run(view: fn() -> Vec<ui::Node>) {
    VIEW.with(|slot| *slot.borrow_mut() = Some(view));
}

/// `run`, for a page that fills its tab edge to edge, so its toolbar runs to the tab's edges.
pub fn run_filled(view: fn() -> Vec<ui::Node>) {
    ui::fill();
    run(view);
}

/// Runs the tasks that can go on, then builds the page and sends it if it changed.
fn settle() {
    task::run_ready();
    let Some(view) = VIEW.with(|slot| *slot.borrow()) else {
        return;
    };
    let json = ui::render(view());
    let changed = LAST.with(|last| {
        let changed = *last.borrow() != json;
        if changed {
            last.borrow_mut().clone_from(&json);
        }
        changed
    });
    if changed {
        // SAFETY: the pointer and length are of a live `String`, which the host copies before this returns.
        unsafe { host::ffi::render(json.as_ptr(), json.len()) };
    }
}

/// `settle` for a line a program printed: its listeners run now, and the page is built at the end of the frame, once for
/// all the lines that came in it.
fn settle_output() {
    task::run_ready();
    if BUILD_WAITING.with(|waiting| waiting.replace(true)) {
        return;
    }
    // The timer's turn settles, which builds the page.
    task::spawn(async {
        host::sleep(OUTPUT_FRAME_MS).await;
        BUILD_WAITING.with(|waiting| waiting.set(false));
    });
    task::run_ready();
}

/// A string the host wrote into memory `wings_alloc` gave it.
pub(crate) unsafe fn taken(at: *mut u8, len: usize) -> String {
    // SAFETY: `at` came from `wings_alloc(len)`, a `Vec` of that capacity, and the host filled all of it with UTF-8.
    unsafe { String::from_utf8_unchecked(Vec::from_raw_parts(at, len, len)) }
}

#[unsafe(no_mangle)]
pub extern "C" fn wings_alloc(len: usize) -> *mut u8 {
    let mut bytes = Vec::<u8>::with_capacity(len);
    let at = bytes.as_mut_ptr();
    std::mem::forget(bytes);
    at
}

unsafe extern "Rust" {
    /// The plugin's entry: it sets its state up and calls `run`.
    fn start();
}

#[unsafe(no_mangle)]
pub extern "C" fn wings_start() {
    // SAFETY: the plugin crate defines `start` with `#[unsafe(no_mangle)]`, taking and returning nothing.
    unsafe { start() };
    settle();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wings_event(handler: *mut u8, handler_len: usize, payload: *mut u8, payload_len: usize) {
    // SAFETY: both are strings the host wrote into `wings_alloc` memory.
    let (handler, payload) = unsafe { (taken(handler, handler_len), taken(payload, payload_len)) };
    if ui::dispatch(&handler, serde_json::from_str(&payload).unwrap_or(Value::Null)) {
        // The handler says the page is as it was: the tasks it woke run, and the page isn't built.
        task::run_ready();
        return;
    }
    settle();
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wings_deliver(kind: *mut u8, kind_len: usize, id: u32, text: *mut u8, text_len: usize) {
    // SAFETY: both are strings the host wrote into `wings_alloc` memory.
    let (kind, text) = unsafe { (taken(kind, kind_len), taken(text, text_len)) };
    let output = kind == "output";
    ui::take_unchanged();
    host::deliver(&kind, id, text);
    if output {
        settle_output()
    } else if ui::take_unchanged() {
        // A listener said nothing it shows changed: its tasks run, and the page isn't built.
        task::run_ready();
    } else {
        settle()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn wings_timer(id: u32) {
    host::fired(id);
    settle();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        static BUILDS: Cell<u32> = const { Cell::new(0) };
        static SAID: Cell<bool> = const { Cell::new(false) };
        static MOVED: Cell<bool> = const { Cell::new(false) };
        static CLICKED: Cell<u32> = const { Cell::new(0) };
        static PASTED: Cell<u32> = const { Cell::new(0) };
    }

    fn view() -> Vec<ui::Node> {
        BUILDS.with(|builds| builds.set(builds.get() + 1));
        vec![ui::button("Go", "ghost", false, || {}).on("onChange", |_| {
            if SAID.with(Cell::get) {
                ui::unchanged();
            }
        })]
    }

    /// Sends the host's event for the handler `name`, as `wings_event` takes it.
    fn event(name: &str) {
        let give = |text: &str| {
            let at = wings_alloc(text.len());
            // SAFETY: `at` has room for `text.len()` bytes, and `wings_event` takes the memory as a string of that length.
            unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), at, text.len()) };
            at
        };
        let payload = "{}";
        // SAFETY: both strings are in `wings_alloc` memory, as the host leaves them.
        unsafe { wings_event(give(name), name.len(), give(payload), payload.len()) };
    }

    fn builds() -> u32 {
        BUILDS.with(Cell::get)
    }

    #[test]
    fn an_event_whose_handler_says_unchanged_builds_no_page_and_the_next_one_builds_it_from_what_is_then() {
        run(view);
        settle();
        let name = ui::handler_named(":onChange");
        let first = builds();
        // An ordinary event builds the page, as before.
        event(&name);
        assert_eq!(builds(), first + 1);
        // One that says unchanged doesn't, however many come.
        SAID.with(|said| said.set(true));
        for _ in 0..5 {
            event(&name);
        }
        assert_eq!(builds(), first + 1);
        // The next one that doesn't say so builds it.
        SAID.with(|said| said.set(false));
        event(&name);
        assert_eq!(builds(), first + 2);
    }

    fn moving() -> Vec<ui::Node> {
        let field = ui::Node::new("Textarea").on("onPasteImage", |_| PASTED.with(|pasted| pasted.set(pasted.get() + 1)));
        let click = ui::Node::new("Button").on("onClick", |_| CLICKED.with(|clicked| clicked.set(clicked.get() + 1)));
        match MOVED.with(Cell::get) {
            true => vec![ui::stack().child(ui::stack()), field],
            false => vec![field, click],
        }
    }

    #[test]
    fn an_event_for_a_handler_the_page_drew_before_it_moved_still_reaches_it() {
        run(moving);
        settle();
        let drawn = ui::handler_named(":onPasteImage");
        let clicked = ui::handler_named(":onClick");
        // The page is built again with the field a place lower, before the app has drawn that and while it still
        // sends the name it drew last.
        MOVED.with(|moved| moved.set(true));
        settle();
        assert_ne!(ui::handler_named(":onPasteImage"), drawn);
        event(&drawn);
        assert_eq!(PASTED.with(Cell::get), 1);
        // A click may hold the index of a row that has changed, so one for a node that is gone is dropped.
        event(&clicked);
        assert_eq!(CLICKED.with(Cell::get), 0);
    }
}

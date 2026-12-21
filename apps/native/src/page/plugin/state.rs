//! State belongs to a host-created tab or block instance, never an id supplied by page JavaScript.

use std::{
    hash::{BuildHasher, Hasher},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use serde_json::Value;

/// A key no other tab has: random, from the hasher seeds the system gives each process.
fn new_key() -> String {
    static MADE: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(MADE.fetch_add(1, Ordering::Relaxed));
    format!("{:016x}", hasher.finish())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum StatePlace {
    Tab,
    Block,
    /// A page in a sidebar, which keeps no state; it only names its header (`setTabTitle`).
    Sidebar,
    /// A page in a window of its own, which keeps no state; it may close its window (`closeTab`).
    Window,
}

struct State {
    value: Value,
    save: Box<dyn Fn(Value) -> Result<(), String> + Send + Sync>,
    /// What a tab's page says of the agent it runs, for the sidebar's Agents.
    agent: Option<TabAgent>,
    /// What a tab's page names its tab, or a sidebar's page its header, in place of its view's or sidebar's title.
    title: Option<String>,
    /// Called when the agent or the title changes, so the window draws them again.
    agent_changed: Option<Box<dyn Fn() + Send + Sync>>,
    /// Closes the tab that holds this state, when its page asks.
    close: Option<Box<dyn Fn(&FrameState) + Send + Sync>>,
    /// Brings the tab that holds this state to the front, when another page of its plugin asks (`showPage`).
    show: Option<Box<dyn Fn(&FrameState) + Send + Sync>>,
    /// Sizes the window that holds this state to a width and height in points, and answers with the size it got.
    resize: Option<Box<dyn Fn(f64, f64, crate::page::runtime::Reply) + Send + Sync>>,
    /// Moves the tab that holds this state into the project that holds a folder, when its page asks (`moveTab`), and
    /// answers with that project.
    move_to: Option<Box<dyn Fn(&FrameState, std::path::PathBuf, crate::page::runtime::Reply) + Send + Sync>>,
    /// The frame that runs the page now, whose programs are the page's.
    frame: Option<u64>,
    /// The tab's own name, which it keeps when Wings restarts: the programs the terminal server kept running for the tab
    /// are for the page of the tab with the same key.
    key: String,
    /// The project the tab belongs to, which `project` answers for its page whichever project is on screen.
    project: Option<std::path::PathBuf>,
}

/// An agent a tab's page runs, as the sidebar lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct TabAgent {
    /// `working`, `blocked`, `done` or `idle`.
    pub state: String,
    pub name: String,
    /// What it does now, or what it waits for.
    pub summary: Option<String>,
    /// It shows a prompt that a message could answer, so other agents' messages are refused.
    pub asking: bool,
    /// The Claude Code session it runs, for Wings' `list_sessions`.
    pub session_id: Option<String>,
    /// The Claude Code account it runs under, by name, `Some(None)` being the default one. `None` while the page hasn't said.
    pub account: Option<Option<String>>,
    /// The provider mark its card wears (`icons::provider_mark`), the Claude mark when `None`.
    pub mark: Option<String>,
    /// The Claude Code session of the agent that opened it (Claude chat's `open_chat`): the sidebar lists it under that
    /// agent's row, in whichever project it runs.
    pub opener: Option<String>,
}

#[derive(Clone)]
pub struct FrameState {
    place: StatePlace,
    state: Arc<Mutex<State>>,
}

impl FrameState {
    pub fn new(
        place: StatePlace,
        initial: Option<Value>,
        save: impl Fn(Value) -> Result<(), String> + Send + Sync + 'static,
    ) -> Self {
        Self {
            place,
            state: Arc::new(Mutex::new(State {
                value: initial.unwrap_or(Value::Null),
                save: Box::new(save),
                agent: None,
                title: None,
                agent_changed: None,
                close: None,
                show: None,
                resize: None,
                move_to: None,
                frame: None,
                key: new_key(),
                project: None,
            })),
        }
    }

    /// The same, as the tab whose key was `key` before Wings restarted. A key that isn't one this made is ignored.
    pub fn with_key(self, key: Option<String>) -> Self {
        if let Some(key) = key.filter(|key| key.len() == 16 && key.bytes().all(|b| b.is_ascii_hexdigit())) {
            self.state.lock().unwrap().key = key;
        }
        self
    }

    /// The same, as a tab of `project`.
    pub fn in_project(self, project: std::path::PathBuf) -> Self {
        self.state.lock().unwrap().project = Some(project);
        self
    }

    /// The tab now belongs to `project`, moved there (`moveTab`).
    pub(crate) fn set_project(&self, project: std::path::PathBuf) {
        self.state.lock().unwrap().project = Some(project);
    }

    /// The project the tab belongs to, for a tab; none for a block or a tab made without one.
    pub(crate) fn project(&self) -> Option<std::path::PathBuf> {
        self.state.lock().unwrap().project.clone().filter(|_| self.is_tab())
    }

    /// The tab's own name, which it keeps when Wings restarts.
    pub fn key(&self) -> String {
        self.state.lock().unwrap().key.clone()
    }

    /// Calls `changed` each time the page says what its agent does or names its tab.
    pub fn on_agent(self, changed: impl Fn() + Send + Sync + 'static) -> Self {
        self.state.lock().unwrap().agent_changed = Some(Box::new(changed));
        self
    }

    /// Calls `close` with this state when its tab's page asks to close the tab.
    pub fn on_close(self, close: impl Fn(&FrameState) + Send + Sync + 'static) -> Self {
        self.state.lock().unwrap().close = Some(Box::new(close));
        self
    }

    /// Calls `resize` when the page in the window that holds this state asks for a size (`resizeWindow`).
    pub fn on_resize(self, resize: impl Fn(f64, f64, crate::page::runtime::Reply) + Send + Sync + 'static) -> Self {
        self.state.lock().unwrap().resize = Some(Box::new(resize));
        self
    }

    pub(super) fn resize(&self, width: f64, height: f64, reply: crate::page::runtime::Reply) {
        match (&self.state.lock().unwrap().resize, self.place) {
            (Some(resize), StatePlace::Window) => resize(width, height, reply),
            _ => reply.err("Only a page in a window of its own can size its window".into()),
        }
    }

    /// Calls `move_to` with this state and a folder when its tab's page asks to move the tab into the project that holds it.
    pub fn on_move(self, move_to: impl Fn(&FrameState, std::path::PathBuf, crate::page::runtime::Reply) + Send + Sync + 'static) -> Self {
        self.state.lock().unwrap().move_to = Some(Box::new(move_to));
        self
    }

    pub(super) fn move_to(&self, folder: std::path::PathBuf, reply: crate::page::runtime::Reply) {
        match (&self.state.lock().unwrap().move_to, self.place) {
            (Some(move_to), StatePlace::Tab) => move_to(self, folder, reply),
            _ => reply.err("Only a page shown as a tab can move its tab".into()),
        }
    }

    /// Calls `show` with this state when another page of the plugin asks to bring its tab to the front.
    pub fn on_show(self, show: impl Fn(&FrameState) + Send + Sync + 'static) -> Self {
        self.state.lock().unwrap().show = Some(Box::new(show));
        self
    }

    pub(super) fn is_tab(&self) -> bool {
        self.place == StatePlace::Tab
    }

    /// Whether this is a sidebar page's, which has no place its programs stay at.
    pub(super) fn in_sidebar(&self) -> bool {
        self.place == StatePlace::Sidebar
    }

    pub(super) fn show(&self) -> Result<(), String> {
        match (&self.state.lock().unwrap().show, self.place) {
            (Some(show), StatePlace::Tab) => Ok(show(self)),
            _ => Err("Only a page shown as a tab can be brought to the front".into()),
        }
    }

    /// Whether `other` is this same tab's or block's state.
    pub fn same(&self, other: &FrameState) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub(super) fn close(&self) -> Result<(), String> {
        match (&self.state.lock().unwrap().close, self.place) {
            (Some(close), StatePlace::Tab | StatePlace::Window) => Ok(close(self)),
            _ => Err("Only a page shown as a tab or in a window of its own can close it".into()),
        }
    }

    pub(super) fn set_frame(&self, frame: u64) {
        self.state.lock().unwrap().frame = Some(frame);
    }

    /// The frame that runs the page now.
    pub fn frame(&self) -> Option<u64> {
        self.state.lock().unwrap().frame
    }

    pub fn agent(&self) -> Option<TabAgent> {
        self.state.lock().unwrap().agent.clone()
    }

    pub(crate) fn set_agent(&self, agent: Option<TabAgent>) -> Result<(), String> {
        if self.place != StatePlace::Tab {
            return Err("Only a page shown as a tab can show as an agent".into());
        }
        let mut state = self.state.lock().unwrap();
        if state.agent != agent {
            state.agent = agent;
            if let Some(changed) = &state.agent_changed {
                changed();
            }
        }
        Ok(())
    }

    /// What the page named its tab or sidebar header, if it did.
    pub fn title(&self) -> Option<String> {
        self.state.lock().unwrap().title.clone()
    }

    pub(crate) fn set_title(&self, title: Option<String>) -> Result<(), String> {
        if self.place == StatePlace::Block {
            return Err("Only a page shown as a tab or in a sidebar can name its tab".into());
        }
        let mut state = self.state.lock().unwrap();
        if state.title != title {
            state.title = title;
            if let Some(changed) = &state.agent_changed {
                changed();
            }
        }
        Ok(())
    }

    pub fn value(&self) -> Value {
        self.state.lock().unwrap().value.clone()
    }

    pub(super) fn read(&self, place: StatePlace) -> Value {
        if place == self.place {
            self.value()
        } else {
            Value::Null
        }
    }

    pub(super) fn write(&self, place: StatePlace, value: Value) -> Result<(), String> {
        if place != self.place {
            return Err("The page isn't shown in that placement".into());
        }
        let limit = if place == StatePlace::Tab {
            64_000
        } else {
            16_000
        };
        let text = value.to_string();
        if text.encode_utf16().count() > limit {
            return Err(format!(
                "{} state is limited to {} KB",
                if place == StatePlace::Tab {
                    "Tab"
                } else {
                    "Block"
                },
                limit / 1000
            ));
        }
        let mut state = self.state.lock().unwrap();
        (state.save)(value.clone())?;
        state.value = value;
        Ok(())
    }
}

//! What only the chat's page draws from, kept beside `Session::items`: the conversation's entry each row is, and the calls
//! as the view draws them. Main's module keeps none of it (`Drawn` there holds nothing), so the session's own code asks it
//! only for what both can do: move or drop the rows from a place on.

#[cfg(any(feature = "chat", test))]
use {super::*, std::collections::BTreeMap};

/// The places in `items` the session keeps something for move together: a row put in shifts every one from there on
/// (`Session::shift_from`), a cut drops every one from there (`Session::truncate_at`).
#[cfg(any(feature = "chat", test))]
#[derive(Debug, Default)]
pub(super) struct Drawn {
    /// The conversation's entry each row of `items` is, by its place there (`rows.rs`): the messages and replies the view
    /// draws from it. Only the session's own, as a subagent's lines make no frames.
    rows: BTreeMap<usize, String>,
    /// The first row of each entry in `rows`, by the entry's id: a call told twice has two rows and one id.
    places: HashMap<String, usize>,
    /// Each call's row as the view draws it, by its entry's id, made from the entry (`Session::call_by_id`).
    pub calls: HashMap<String, Tool>,
    /// The ids of the subagent calls (`Task`, `Agent`) in `calls`, in the order they were first told: what the screens that
    /// list the session's subagents read, so none walks every row for them.
    pub helpers: Vec<String>,
    /// The ids of the calls in `calls` with no output yet, in the order they were first told, shell commands of yours left out.
    pub open_calls: Vec<String>,
    /// The entry of the job item that ended each call that went to the background, by the call's id: the last one told.
    pub ended: HashMap<String, String>,
}

#[cfg(any(feature = "chat", test))]
impl Drawn {
    pub fn rows(&self) -> &BTreeMap<usize, String> {
        &self.rows
    }

    /// The id of the entry the row at `at` is.
    pub fn id_at(&self, at: usize) -> Option<&str> {
        self.rows.get(&at).map(String::as_str)
    }

    /// The first row that is the entry `id`.
    pub fn place_of(&self, id: &str) -> Option<usize> {
        self.places.get(id).copied()
    }

    /// The row at `at` is the entry `id`.
    pub fn set_row(&mut self, at: usize, id: String) {
        let old = self.rows.insert(at, id.clone());
        if let Some(old) = old.filter(|old| *old != id) {
            self.forget(&old, at);
        }
        self.places.entry(id).and_modify(|first| *first = (*first).min(at)).or_insert(at);
    }

    /// The row at `at` is none.
    pub fn remove_row(&mut self, at: usize) {
        if let Some(old) = self.rows.remove(&at) {
            self.forget(&old, at);
        }
    }

    /// The row of `id` at `at` is gone: its first row is the next one it has, if any.
    fn forget(&mut self, id: &str, at: usize) {
        if self.places.get(id) == Some(&at) {
            match self.rows.iter().find(|(_, of)| *of == id) {
                Some((next, _)) => self.places.insert(id.to_owned(), *next),
                None => self.places.remove(id),
            };
        }
    }

    /// A row was put in at `at`: the rows from there on are one place later.
    pub fn shift_from(&mut self, at: usize) {
        self.rows = std::mem::take(&mut self.rows).into_iter().map(|(of, id)| (if of >= at { of + 1 } else { of }, id)).collect();
        self.places.values_mut().filter(|first| **first >= at).for_each(|first| *first += 1);
    }

    /// The rows from `at` on are gone.
    pub fn truncate_at(&mut self, at: usize) {
        for id in self.rows.split_off(&at).into_values() {
            if self.places.get(&id).is_some_and(|first| *first >= at) {
                self.places.remove(&id);
            }
        }
    }
}

#[cfg(not(any(feature = "chat", test)))]
#[derive(Debug, Default)]
pub(super) struct Drawn;

#[cfg(not(any(feature = "chat", test)))]
impl Drawn {
    pub fn remove_row(&mut self, _: usize) {}
    pub fn shift_from(&mut self, _: usize) {}
    pub fn truncate_at(&mut self, _: usize) {}
}

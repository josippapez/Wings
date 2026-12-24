//! The saved schedules and "assigned" entries, under the keys Schedules has always used. Main is the only writer.

use crate::{
    assigned::Watch,
    schedule::Schedule,
};
use serde_json::{Value, json};
#[cfg(not(test))]
use wings_plugin::host::storage;

/// The SDK's storage keeps nothing outside Wings, so a test's is this, one for each thread.
#[cfg(test)]
mod storage {
    use serde_json::Value;
    use std::{cell::RefCell, collections::HashMap};

    thread_local! {
        static KEPT: RefCell<HashMap<String, Value>> = RefCell::new(HashMap::new());
    }

    pub fn get(key: &str) -> Result<Value, String> {
        Ok(KEPT.with(|kept| kept.borrow().get(key).cloned().unwrap_or(Value::Null)))
    }

    pub fn set(key: &str, value: &Value) -> Result<(), String> {
        KEPT.with(|kept| kept.borrow_mut().insert(key.to_owned(), value.clone()));
        Ok(())
    }
}

pub const SCHEDULES: &str = "schedules";
pub const WATCHES: &str = "assigned";
const UNASKED: &str = "unasked";

/// Where agents add and change schedules without the "Allow this?" dialog. Only the user's switches on the Schedules page
/// change it: no tool does.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Unasked {
    pub everywhere: bool,
    /// The ids of the projects, never of a worktree: one follows its project.
    pub projects: Vec<String>,
}

impl Unasked {
    pub fn covers(&self, project_id: &str) -> bool {
        self.everywhere || self.projects.iter().any(|id| id == project_id)
    }
}

pub fn read_unasked() -> Result<Unasked, String> {
    let saved = storage::get(UNASKED)?;
    Ok(Unasked { everywhere: saved["everywhere"] == true, projects: saved["projects"].as_array().map(|list| list.iter().filter_map(|id| id.as_str().map(str::to_owned)).collect()).unwrap_or_default() })
}

/// Turns asking off, or on again, for one project, or for all of them without a `project_id`.
pub fn set_unasked(project_id: Option<&str>, on: bool) -> Result<(), String> {
    let mut unasked = read_unasked()?;
    match project_id {
        None => unasked.everywhere = on,
        Some(project_id) => {
            unasked.projects.retain(|id| id != project_id);
            if on {
                unasked.projects.push(project_id.to_owned());
            }
        }
    }
    storage::set(UNASKED, &json!({ "everywhere": unasked.everywhere, "projects": unasked.projects }))
}

pub fn read_schedules() -> Result<Vec<Schedule>, String> {
    Ok(storage::get(SCHEDULES)?.as_array().map(|list| list.iter().filter_map(Schedule::from_json).collect()).unwrap_or_default())
}

pub fn read_watches() -> Result<Vec<Watch>, String> {
    Ok(storage::get(WATCHES)?.as_array().map(|list| list.iter().filter_map(Watch::from_json).collect()).unwrap_or_default())
}

pub fn save_schedules(list: &[Schedule]) -> Result<(), String> {
    storage::set(SCHEDULES, &Value::Array(list.iter().map(Schedule::to_json).collect()))
}

pub fn save_watches(list: &[Watch]) -> Result<(), String> {
    storage::set(WATCHES, &Value::Array(list.iter().map(Watch::to_json).collect()))
}

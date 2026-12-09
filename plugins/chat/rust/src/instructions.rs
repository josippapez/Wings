//! What the `/memory` dialog holds while it edits an instruction file (`CLAUDE.md`, `CLAUDE.local.md`): which files it can
//! edit, the text typed, whether it is unsaved, how a read of the file went, and what "Draft for me" asks Claude. The reading,
//! saving and the buttons are in `setup_view.rs`.

/// The file names the manifest's `writeFiles` lists, which are the ones the dialog offers Edit for.
pub const WRITABLE: [&str; 2] = ["CLAUDE.md", "CLAUDE.local.md"];
/// The most bytes of a file the dialog opens: a bigger one is better edited elsewhere (and the page's text box takes 200,000).
const MAX_BYTES: usize = 150_000;

/// Whether the dialog can edit the file at `path`: a full path to a file with one of the names above.
pub fn editable(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    path.starts_with('/') && WRITABLE.contains(&name)
}

/// The file being edited and what is typed in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Editor {
    pub path: String,
    /// Claude Code's name for the file, like "User instructions".
    pub label: String,
    /// The file is being read.
    pub reading: bool,
    /// The file is there. False for one not made yet, which saving makes.
    pub exists: bool,
    /// The text the file had when it was read, which a save checks it still has.
    pub original: String,
    pub text: String,
    pub saving: bool,
    /// Why it couldn't be read or saved, or that it was saved.
    pub notice: Option<(&'static str, String)>,
    /// The file changed on disk since it was read: Reload takes the new text.
    pub changed: bool,
}

impl Editor {
    pub fn new(path: &str, label: &str) -> Self {
        Editor { path: path.to_owned(), label: label.to_owned(), reading: true, exists: false, original: String::new(), text: String::new(), saving: false, notice: None, changed: false }
    }

    /// There is something to save.
    pub fn dirty(&self) -> bool {
        !self.reading && (self.text != self.original || (!self.exists && !self.text.is_empty()))
    }

    /// What "Draft for me" asks Claude: to write the file when it is empty or not there, else to improve it as it is on disk.
    pub fn draft_prompt(&self) -> String {
        let path = &self.path;
        if self.original.trim().is_empty() {
            format!("Draft the instructions file `{path}`. Look through the project first (its README, build and test commands, layout and habits), then write what a new contributor, or you in a new session, needs to know, as short as it can be. Create the file, and tell me what you put in it.")
        } else {
            format!("Improve the instructions file `{path}`. Read it, then check it against the project: keep what is still true, drop what is stale or obvious, and add what is missing, keeping it short. Edit the file in place, and tell me what you changed.")
        }
    }
}

/// How a `cat` of the file went: its text, `None` for a file that isn't there, or why it can't be shown.
pub fn read_outcome(answer: Result<serde_json::Value, String>) -> Result<Option<String>, String> {
    let out = answer?;
    match out["code"].as_i64() {
        Some(0) => {
            let text = out["stdout"].as_str().unwrap_or_default();
            if text.len() > MAX_BYTES { Err(format!("This file is {} KB, more than the {} KB the dialog edits. Open it in your editor.", text.len() / 1000, MAX_BYTES / 1000)) } else { Ok(Some(text.to_owned())) }
        }
        _ if out["stderr"].as_str().is_some_and(|said| said.contains("No such file or directory")) => Ok(None),
        _ => Err(out["stderr"].as_str().map(str::trim).filter(|said| !said.is_empty()).unwrap_or("The file couldn't be read.").to_owned()),
    }
}

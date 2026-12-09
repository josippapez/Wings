//! What you have picked and typed on a card that isn't answered yet.

use super::*;

/// What you have picked and typed on a card that isn't answered yet.
#[derive(Debug, Default)]
pub struct Draft {
    /// The words for Claude when you deny, or keep planning.
    pub feedback: String,
    /// The proposed text while you edit it before allowing (`edit_key`). None when you are not editing.
    pub edit: Option<String>,
    /// The options picked, as (question, option) places.
    picked: HashSet<(usize, usize)>,
    /// The "Other" text of each question.
    other: HashMap<usize, String>,
    /// The questions whose "Something else" row is picked, which shows its text field.
    other_open: HashSet<usize>,
    /// The question shown, when several are asked one at a time.
    pub step: usize,
    /// What you typed for Claude beside each question's answer, which goes back as its annotation's notes.
    notes: HashMap<usize, String>,
    /// The option of each question whose preview shows: the last one you clicked.
    focus: HashMap<usize, usize>,
}

impl Draft {
    pub fn is_picked(&self, question: usize, option: usize) -> bool {
        self.picked.contains(&(question, option))
    }

    /// Whether the "Something else" row of the question is picked: opened, or holding text.
    pub fn other_picked(&self, question: usize) -> bool {
        self.other_open.contains(&question) || !self.other(question).trim().is_empty()
    }

    /// Picks the "Something else" row, or takes it back (and its text). A question that takes one answer drops its options.
    pub fn toggle_other(&mut self, question: usize, multi: bool) {
        if self.other_picked(question) {
            self.other_open.remove(&question);
            self.other.remove(&question);
            return;
        }
        if !multi {
            self.picked.retain(|(q, _)| *q != question);
        }
        self.other_open.insert(question);
    }

    pub fn other(&self, question: usize) -> &str {
        self.other.get(&question).map_or("", String::as_str)
    }

    /// Picks the option, or takes it back. A question that takes one answer holds one option, and not the other text.
    pub fn toggle(&mut self, question: usize, option: usize, multi: bool) {
        self.focus.insert(question, option);
        if self.picked.remove(&(question, option)) {
            return;
        }
        if !multi {
            self.picked.retain(|(q, _)| *q != question);
            self.other.remove(&question);
            self.other_open.remove(&question);
        }
        self.picked.insert((question, option));
    }

    pub fn set_other(&mut self, question: usize, text: String, multi: bool) {
        if !multi && !text.trim().is_empty() {
            self.picked.retain(|(q, _)| *q != question);
        }
        self.other.insert(question, text);
    }

    pub fn notes(&self, question: usize) -> &str {
        self.notes.get(&question).map_or("", String::as_str)
    }

    pub fn set_notes(&mut self, question: usize, text: String) {
        self.notes.insert(question, text);
    }

    /// The option of `question` whose preview shows: the one you clicked last (None when it has no preview, so another's
    /// isn't shown for it), before any click the first with a preview. None for a question that has none (`preview` is
    /// only sent when Claude Code asked for previews).
    pub fn previewed(&self, question: usize, options: &[wings_plugin::session_provider::QuestionOption]) -> Option<usize> {
        let has = |o: &usize| options.get(*o).is_some_and(|option| option.preview.is_some());
        match self.focus.get(&question) {
            Some(o) => Some(*o).filter(has),
            None => (0..options.len()).find(has),
        }
    }

    /// The annotations that go back with the answers, by question text: the preview of the option picked (a question of
    /// one answer) and your notes. A question with neither has no entry.
    pub fn annotations(&self, questions: &Value) -> Map<String, Value> {
        let mut annotations = Map::new();
        for (q, question) in questions.as_array().into_iter().flatten().enumerate() {
            let options = question["options"].as_array().map(Vec::as_slice).unwrap_or_default();
            let mut note = Map::new();
            let picked = (0..options.len()).find(|o| self.is_picked(q, *o)).filter(|_| question["multiSelect"] != true);
            if let Some(preview) = picked.and_then(|o| option_preview(&options[o])) {
                note.insert("preview".into(), preview.into());
            }
            let notes = self.notes(q).trim();
            if !notes.is_empty() {
                note.insert("notes".into(), notes.into());
            }
            if !note.is_empty() {
                annotations.insert(question["question"].as_str().unwrap_or_default().to_owned(), Value::Object(note));
            }
        }
        annotations
    }

    /// Whether question `question` has an option picked or other text.
    pub fn has_answer(&self, question: usize) -> bool {
        self.picked.iter().any(|(q, _)| *q == question) || !self.other(question).trim().is_empty()
    }

    /// Each question's answer, by its text: the labels picked, then the other text, joined by commas. None while a
    /// question has none.
    pub fn answers(&self, questions: &Value) -> Option<Map<String, Value>> {
        let mut answers = Map::new();
        for (q, question) in questions.as_array()?.iter().enumerate() {
            let mut said: Vec<String> = question["options"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .filter(|(o, _)| self.is_picked(q, *o))
                .filter_map(|(_, option)| option["label"].as_str().map(str::to_owned))
                .collect();
            said.extend(Some(self.other(q).trim().to_owned()).filter(|other| !other.is_empty()));
            if said.is_empty() {
                return None;
            }
            answers.insert(question["question"].as_str().unwrap_or_default().to_owned(), Value::String(said.join(", ")));
        }
        Some(answers)
    }
}

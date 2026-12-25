//! What Ctrl-Z and Ctrl-Y step through in a text field off macOS.

use std::ops::Range;

/// The text with its selection's anchor and caret.
pub(super) type State = (String, usize, usize);

/// The most steps kept, each a copy of the text.
const KEPT: usize = 100;

#[derive(Default)]
pub(super) struct History {
    done: Vec<State>,
    undone: Vec<State>,
    /// The text as the last edit or step left it. A field whose text is another was set from outside, as a sent message
    /// box is emptied, and its steps are of a text that is gone.
    left: String,
    /// Where the typing going on ends, which the next character typed there joins.
    typing: Option<usize>,
}

impl History {
    /// An edit that put `with` in place of `range` of `before`'s text, making `after`.
    pub(super) fn record(&mut self, before: State, range: Range<usize>, with: &str, after: &str) {
        if before.0 != self.left {
            *self = Self::default();
        }
        // A word typed is one step, and the space or line after it starts the next.
        let typed = range.is_empty() && with.chars().count() == 1 && !with.starts_with(char::is_whitespace);
        if !(typed && self.typing == Some(range.start)) {
            self.done.push(before);
            if self.done.len() > KEPT {
                self.done.remove(0);
            }
        }
        self.undone.clear();
        self.typing = (range.is_empty() && with.chars().count() == 1).then(|| range.start + with.len());
        self.left = after.to_owned();
    }

    /// The state before the last edit, or after the one just undone (`redo`), keeping `now` to step back to.
    pub(super) fn step(&mut self, now: State, redo: bool) -> Option<State> {
        if now.0 != self.left {
            *self = Self::default();
        }
        let (from, to) = if redo { (&mut self.undone, &mut self.done) } else { (&mut self.done, &mut self.undone) };
        let state = from.pop()?;
        to.push(now);
        self.typing = None;
        self.left = state.0.clone();
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_in(history: &mut History, text: &mut String, typed: &str) {
        for part in typed.chars() {
            let at = text.len();
            let before = (text.clone(), at, at);
            text.push(part);
            history.record(before, at..at, &part.to_string(), text);
        }
    }

    #[test]
    fn a_step_undoes_a_word_and_redo_brings_it_back() {
        let (mut history, mut text) = (History::default(), String::new());
        type_in(&mut history, &mut text, "one two");
        let back = history.step((text, 7, 7), false).unwrap();
        assert_eq!(back.0, "one");
        let back = history.step(back, false).unwrap();
        assert_eq!(back.0, "");
        assert_eq!(history.step(back.clone(), false), None);
        assert_eq!(history.step(back, true).unwrap().0, "one");
    }

    #[test]
    fn a_text_set_from_outside_forgets_the_steps() {
        let (mut history, mut text) = (History::default(), String::new());
        type_in(&mut history, &mut text, "sent");
        assert_eq!(history.step((String::new(), 0, 0), false), None);
    }
}

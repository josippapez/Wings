//! Your messages and Claude's questions with their code drawn as code: a `code` span in backticks as a chip in monospace,
//! and a fence of three backticks or tildes as a code block. Nothing else in them is Markdown (a `*` or a `#` you typed
//! stays as typed), unlike Claude's replies, which `edits_view::prose` draws as Markdown whole.

use wings_plugin::ui::{Node, stack, text};

use crate::{
    chat::Chat,
    copy::{Part, parts},
};

/// `said` as one line of text with each backtick span in monospace. A span closes at the same number of backticks on its
/// own line, so a lone backtick or an unclosed one stays as it was typed. Without a backtick it is a plain `Text`.
pub fn inline(said: &str) -> Node {
    if !said.contains('`') {
        return text(said);
    }
    let mut line = Node::new("Text");
    let mut plain = String::new();
    let mut at = 0;
    while at < said.len() {
        let rest = &said[at..];
        let ticks = rest.len() - rest.trim_start_matches('`').len();
        if ticks > 0 {
            match span(&rest[ticks..], ticks) {
                Some(code) => {
                    if !plain.is_empty() {
                        line = line.text(std::mem::take(&mut plain));
                    }
                    line = line.child(Node::new("Text").prop("mono", true).text(code));
                    at += ticks * 2 + code.len();
                }
                None => {
                    plain.push_str(&rest[..ticks]);
                    at += ticks;
                }
            }
            continue;
        }
        let end = rest.find('`').unwrap_or(rest.len());
        plain.push_str(&rest[..end]);
        at += end;
    }
    if !plain.is_empty() {
        line = line.text(plain);
    }
    line
}

/// What `after` (the text after an opening run of `ticks` backticks) holds up to the run of exactly that many that closes
/// it, on the same line and not empty.
fn span(after: &str, ticks: usize) -> Option<&str> {
    let line = after.split('\n').next().unwrap_or_default();
    let mut from = 0;
    while let Some(found) = line[from..].find('`') {
        let start = from + found;
        let run = line[start..].len() - line[start..].trim_start_matches('`').len();
        if run == ticks {
            return (start > 0).then(|| &line[..start]);
        }
        from = start + run;
    }
    None
}

/// `said` as text with its code blocks: each fence is a block of its own over the lines between, the rest is `inline`. A
/// message with no fence is one `inline` line, as it always was. `key` names the blocks among the page's.
pub fn words(key: &str, said: &str, c: &Chat) -> Node {
    if !said.contains("```") && !said.contains("~~~") {
        return inline(said);
    }
    let mut n = 0;
    stack().prop("gap", "s").children(parts(said).iter().map(|part| match part {
        Part::Text(words) => inline(words),
        Part::Code { lang, text } => {
            n += 1;
            crate::code_view::reply_block(&format!("{key}-{n}"), text, crate::code_view::fence_language(lang), c.wrap_code)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wings_plugin::ui::tree_json;

    fn drawn(said: &str) -> String {
        tree_json(inline(said)).to_string()
    }

    #[test]
    fn a_backtick_span_is_monospace_and_the_rest_is_as_typed() {
        let node = drawn("Run `cargo test` and *not* `x");
        assert_eq!(node.matches("\"mono\":true").count(), 1, "{node}");
        assert!(node.contains("cargo test") && node.contains("Run ") && node.contains(" and *not* `x"), "{node}");
        assert!(!drawn("plain words").contains("mono"));
        assert!(!drawn("an empty `` pair and a lone ` tick").contains("mono"));
    }

    #[test]
    fn a_span_closes_at_the_same_run_of_backticks() {
        let node = drawn("use ``a ` b`` now");
        assert_eq!(node.matches("\"mono\":true").count(), 1, "{node}");
        assert!(node.contains("a ` b"), "{node}");
        assert!(!drawn("`one\ntwo`").contains("mono"), "a span doesn't cross a line");
    }

    #[test]
    fn a_fence_is_a_code_block_between_lines_of_words() {
        let node = crate::chat::with(|c| tree_json(words("said-0", "Try this:\n```rust\nfn main() {}\n```\nand `x`", c)).to_string());
        assert!(node.contains("\"Code\"") && node.contains("fn main() {}") && node.contains("\"language\":\"rust\""), "{node}");
        assert_eq!(node.matches("\"mono\":true").count(), 1, "{node}");
    }
}

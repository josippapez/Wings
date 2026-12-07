//! The `Code` a page sends: lines of code in one box. The page names the language and the app colours the lines, so a
//! page ships no highlighter and a block of thousands of lines is one node.

use std::{collections::HashMap, ops::Range};

use serde_json::{Map, Value};

use super::{Node, Tone, str_prop};

/// The most characters of code one node keeps. The tree as a whole is held to `MAX_JSON_BYTES`.
pub const MAX_CHARS: usize = 400_000;
/// The longest language name kept, in characters.
const LANGUAGE_CHARS: usize = 40;
/// The longest `pair` kept, in characters.
const PAIR_CHARS: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Code {
    pub id: u64,
    pub text: String,
    /// What the fence of a Markdown code block names (`rust`, `ts`), or a file's extension. None when the page gave
    /// none, or it isn't a plain name.
    pub language: Option<String>,
    /// `tone: "success"` or `"danger"`: the code is a run of added or removed lines of a diff, drawn as a tinted band in
    /// place of a card. Another tone but `"muted"`, which is a card, is drawn in its colour the same way.
    pub tone: Option<Tone>,
    /// `variant: "band"`: a diff's unchanged lines, drawn flush like a tinted band but untinted, for the same card.
    pub band: bool,
    /// `scroll: true`: a long line stays on one line and the block scrolls sideways, in place of wrapping under its first
    /// character as the lines of a diff or a tool's output do.
    pub scroll: bool,
    /// `pair`: a `"danger"` band and a `"success"` band with the same `pair` are the removed and added lines of one change,
    /// whose changed words are marked as the diff viewer marks them.
    pub pair: Option<String>,
    /// `gutter`: how many characters each line starts with that aren't its code (its numbers and `+` or `−`), left out
    /// when the two bands' lines are compared.
    pub gutter: usize,
    /// The changed byte ranges of each line, filled in for the two bands of a `pair` once the whole tree is parsed.
    pub changed: Vec<Vec<Range<usize>>>,
}

pub(super) fn parse(id: u64, props: &Map<String, Value>, tone: Option<Tone>) -> Code {
    let text = str_prop(props, "code").unwrap_or_default();
    let text = match text.char_indices().nth(MAX_CHARS) {
        Some((end, _)) => &text[..end],
        None => text,
    };
    let language = str_prop(props, "language")
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= LANGUAGE_CHARS)
        .filter(|name| {
            name.chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '#' | '-' | '.'))
        })
        .map(str::to_owned);
    Code {
        id,
        text: text.to_owned(),
        language,
        // A Markdown quote mutes what it holds, and its code stays a card: as a band it looked like a diff's.
        tone: tone.filter(|tone| *tone != Tone::Muted),
        band: str_prop(props, "variant") == Some("band"),
        scroll: props.get("scroll").and_then(Value::as_bool).unwrap_or(false),
        pair: str_prop(props, "pair").filter(|pair| !pair.is_empty() && pair.chars().count() <= PAIR_CHARS).map(str::to_owned),
        gutter: props.get("gutter").and_then(Value::as_u64).map_or(0, |gutter| gutter.min(MAX_CHARS as u64) as usize),
        changed: Vec::new(),
    }
}

/// Marks the changed words of each removed band in `nodes` and the added band that has its `pair`, once for the tree, so a
/// render only reads them. A `pair` that doesn't name one band of each is left plain.
pub(super) fn mark_changed(nodes: &mut [Node]) {
    fn bands<'a>(nodes: &'a mut [Node], into: &mut Vec<&'a mut Code>) {
        for node in nodes {
            match node {
                Node::Code(code) => {
                    if code.pair.is_some() && matches!(code.tone, Some(Tone::Danger | Tone::Success)) {
                        into.push(code);
                    }
                }
                node => node.parts_mut().into_iter().for_each(|part| bands(part, into)),
            }
        }
    }
    let mut found = Vec::new();
    bands(nodes, &mut found);
    let mut pairs: HashMap<String, (Vec<&mut Code>, Vec<&mut Code>)> = HashMap::new();
    for code in found {
        let pair = pairs.entry(code.pair.clone().unwrap_or_default()).or_default();
        match code.tone {
            Some(Tone::Danger) => pair.0.push(code),
            _ => pair.1.push(code),
        }
    }
    let mut budget = crate::diff::words::FILE_PAIRS;
    for (mut removed, mut added) in pairs.into_values() {
        let ([old], [new]) = (removed.as_mut_slice(), added.as_mut_slice()) else {
            continue;
        };
        let (old_lines, new_lines) = (code_lines(old), code_lines(new));
        fn text<'a>(lines: &[(usize, &'a str)]) -> Vec<&'a str> {
            lines.iter().map(|(_, code)| *code).collect()
        }
        let (a, b) = crate::diff::words::runs(&text(&old_lines), &text(&new_lines), &mut budget);
        let shifted = |lines: &[(usize, &str)], words: Vec<Vec<Range<usize>>>| {
            lines.iter().zip(words).map(|((at, _), words)| words.into_iter().map(|word| at + word.start..at + word.end).collect()).collect()
        };
        (old.changed, new.changed) = (shifted(&old_lines, a), shifted(&new_lines, b));
    }
}

/// Each line of `code` past its gutter, and where in the line that starts: a line shorter than its gutter has no code.
fn code_lines(code: &Code) -> Vec<(usize, &str)> {
    code.text
        .split('\n')
        .map(|line| {
            let at = line.char_indices().nth(code.gutter).map_or(line.len(), |(at, _)| at);
            (at, &line[at..])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn parsed(props: Value) -> Code {
        parse(1, props.as_object().unwrap(), None)
    }

    #[test]
    fn a_code_node_keeps_its_text_and_a_plain_language_name() {
        let code = parsed(json!({ "code": "let a = 1;\nlet b = 2;", "language": " rust " }));
        assert_eq!(code.text, "let a = 1;\nlet b = 2;");
        assert_eq!(code.language.as_deref(), Some("rust"));
        assert_eq!(
            parsed(json!({ "code": "x", "language": "c++" }))
                .language
                .as_deref(),
            Some("c++")
        );
    }

    #[test]
    fn no_language_or_one_that_is_not_a_name_leaves_the_code_plain() {
        assert_eq!(parsed(json!({ "code": "x" })).language, None);
        assert_eq!(
            parsed(json!({ "code": "x", "language": "" })).language,
            None
        );
        assert_eq!(
            parsed(json!({ "code": "x", "language": "a b" })).language,
            None
        );
        assert_eq!(
            parsed(json!({ "code": "x", "language": "x".repeat(41) })).language,
            None
        );
        assert_eq!(parsed(json!({ "code": "x", "language": 3 })).language, None);
    }

    #[test]
    fn a_tone_makes_it_a_band() {
        assert_eq!(
            parse(
                1,
                json!({ "code": "x" }).as_object().unwrap(),
                Some(Tone::Danger)
            )
            .tone,
            Some(Tone::Danger)
        );
        assert_eq!(parsed(json!({ "code": "x" })).tone, None);
        let quoted = parse(1, json!({ "code": "x" }).as_object().unwrap(), Some(Tone::Muted));
        assert_eq!(quoted.tone, None, "code in a quote is a card");
    }

    #[test]
    fn code_past_the_limit_is_cut_at_a_character() {
        let long = "é".repeat(MAX_CHARS + 5);
        assert_eq!(
            parsed(json!({ "code": long })).text.chars().count(),
            MAX_CHARS
        );
        assert_eq!(parsed(json!({})).text, "");
    }
}

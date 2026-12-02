//! The `Diagram` a page sends: the source of a diagram in a text language (`kind: "mermaid"`), which the app draws as a
//! picture on a thread of its own (`page::diagram`). The page ships no renderer and no image. The source is also kept as a
//! `Code` node, which the diagram shows under "Source", draws on its own when the source can't be drawn, and which copies
//! and selects as any code block does.

use serde_json::{Map, Value, json};

use super::{Node, Tone, code, str_prop};

/// The most characters of source a diagram draws. A longer one is shown as code with a note, not laid out.
pub const MAX_SOURCE_CHARS: usize = 20_000;
/// Set on the id of the `Code` node a diagram holds, so it can't be one of the page's own.
const SOURCE_ID_BIT: u64 = 1 << 63;

#[derive(Clone, Debug, PartialEq)]
pub struct Diagram {
    pub id: u64,
    pub source: String,
    /// One `Node::Code` with the source, which the page's walks (copy, find, a right press) see as they see any other.
    pub code: Vec<Node>,
}

/// `kind: "mermaid"` and nothing else: a kind this Wings doesn't know is dropped, as an unknown node is.
pub(super) fn parse(id: u64, props: &Map<String, Value>) -> Option<Diagram> {
    if str_prop(props, "kind") != Some("mermaid") {
        return None;
    }
    let source = str_prop(props, "source").unwrap_or_default();
    let source = match source.char_indices().nth(code::MAX_CHARS) {
        Some((end, _)) => &source[..end],
        None => source,
    };
    let props = json!({ "code": source, "language": "mermaid", "scroll": true });
    let code = code::parse(id | SOURCE_ID_BIT, props.as_object().expect("an object"), None::<Tone>);
    Some(Diagram { id, source: source.to_owned(), code: vec![Node::Code(code)] })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(props: Value) -> Option<Diagram> {
        parse(7, props.as_object().unwrap())
    }

    #[test]
    fn a_mermaid_diagram_keeps_its_source_as_a_code_node() {
        let diagram = parsed(json!({ "kind": "mermaid", "source": "flowchart LR\n A-->B" })).unwrap();
        assert_eq!(diagram.source, "flowchart LR\n A-->B");
        let [Node::Code(code)] = &diagram.code[..] else { panic!("one code node") };
        assert_eq!(code.text, diagram.source);
        assert_ne!(code.id, diagram.id, "its own id");
    }

    #[test]
    fn another_kind_or_none_is_not_a_diagram() {
        assert_eq!(parsed(json!({ "kind": "plantuml", "source": "x" })), None);
        assert_eq!(parsed(json!({ "source": "x" })), None);
    }
}

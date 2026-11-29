//! The pieces both pages draw with, as the nodes `wings-plugin-ui/native` makes of them.

use crate::html::{Block, Kind, mention_id};
use serde_json::{Value, json};
use std::collections::HashMap;
use wings_plugin::{
    format::{ago, parse_time},
    host,
    ui::{Node, card, muted, row, stack, text, title},
};

pub fn gap(node: Node, gap: &str) -> Node {
    node.prop("gap", gap)
}

pub fn strong(text: impl Into<String>) -> Node {
    title(text)
}

/// A fact as muted text, with its tone only when it is a status.
pub fn fact(label: impl Into<String>) -> Node {
    muted(label).prop("size", "small")
}

pub fn avatar(name: &str, small: bool) -> Node {
    let avatar = Node::new("Avatar").prop("name", name);
    if small { avatar.prop("size", "small") } else { avatar }
}

/// A dot in a type's tone.
pub fn type_dot(tone: &str) -> Node {
    Node::new("Dot").prop("tone", tone)
}

/// A state's dot, in the tones a `Dot` takes.
pub fn tone_dot(tone: Option<&str>) -> Node {
    match tone {
        Some(tone) => Node::new("Dot").prop("tone", tone),
        None => Node::new("Dot"),
    }
}

/// A badge of `variant` ("outline", "secondary"), with a tone when it has one, to put its content in.
pub fn badge(variant: &str, tone: Option<&str>) -> Node {
    let badge = Node::new("Badge").prop("variant", variant);
    match tone {
        Some(tone) => badge.prop("tone", tone),
        None => badge,
    }
}

pub fn pill(label: impl Into<String>, variant: &str, tone: Option<&str>) -> Node {
    badge(variant, tone).text(label)
}

/// A pill that is a button, as plugin-ui.css draws a `SummaryChip` with an `onClick`.
pub fn pill_button(label: impl Into<String>, tone: Option<&str>, on_click: impl Fn() + 'static) -> Node {
    pill(label, "outline", tone).on("onClick", move |_| on_click())
}

pub fn skeleton(width: Value, height: u32) -> Node {
    Node::new("Skeleton").prop("width", width).prop("height", height)
}

/// Skeletons that stand in for a section, announced once as `label`.
pub fn skeletons(label: &str, bones: Vec<Node>) -> Node {
    gap(stack(), "s").child(Node::new("Spinner").prop("label", label)).children(bones)
}

/// What a view shows with nothing to list and nothing to add to its title.
pub fn empty_title(title: &str) -> Node {
    Node::new("Empty").child(Node::new("Slot").prop("name", "title").text(title))
}

/// A card with its content in a column.
pub fn card_of(content: Vec<Node>) -> Node {
    card().child(gap(stack(), "m").children(content))
}

/// How long ago `iso` was, or none when it isn't a date.
pub fn time_text(iso: &str) -> Option<String> {
    parse_time(iso).map(|ms| ago(ms, host::now()))
}

/// A code block: a card of monospace lines.
fn code_block(code: &str) -> Node {
    let lines = code.split('\n').map(|line| gap(row(), "m").prop("align", "baseline").child(text(if line.is_empty() { " " } else { line }).prop("mono", true).prop("size", "small").prop("grow", true)));
    card().child(gap(stack(), "none").children(lines))
}

/// People by id, as the page learnt them: the name, or nothing for one that couldn't be found.
pub type Names = HashMap<String, String>;

/// One line of a description or a comment, with the looks of its parts.
fn line(block: &Block, names: &Names) -> Node {
    let mut line = Node::new("Text").prop("grow", true);
    if block.kind == Kind::Heading {
        line = line.prop("weight", "strong");
    }
    for span in &block.spans {
        let look = &span.look;
        let name = look.mention.as_ref().filter(|_| mention_id(&span.text).is_some()).map(|id| format!("@{}", names.get(id).filter(|name| !name.is_empty()).map_or("someone", String::as_str)));
        if look.strong || look.mono || look.muted || look.italic || look.strike || look.href.is_some() || look.mention.is_some() {
            let mut part = Node::new("Text").text(name.as_deref().unwrap_or(&span.text));
            if look.strong || look.mention.is_some() {
                part = part.prop("weight", "strong");
            }
            if look.mono {
                part = part.prop("mono", true);
            }
            if look.muted {
                part = part.prop("tone", "muted");
            }
            if look.italic {
                part = part.prop("italic", true);
            }
            if look.strike {
                part = part.prop("strike", true);
            }
            if let Some(href) = look.href.clone() {
                part = part.on("onClick", move |_| drop(host::call("openUrl", json!({ "url": href }))));
            }
            line = line.child(part);
        } else {
            line = line.text(span.text.as_str());
        }
    }
    if block.kind != Kind::Item && block.depth == 0 {
        return line;
    }
    // List items indent by an em space a level, as the native app has no padding to give a row.
    let marker = format!("{}{}", "\u{2003}".repeat(block.depth.saturating_sub(1)), if block.kind == Kind::Item { block.marker.as_deref().unwrap_or_default() } else { "\u{2003}" });
    gap(row(), "s").prop("align", "start").child(muted(marker)).child(line)
}

/// Whether the block at `at` starts a group on its own: a real heading, or a paragraph that is all bold with more after it.
/// Bold lines in a row are one heading's lines, not a heading each.
fn is_head(blocks: &[Block], at: usize) -> bool {
    let block = &blocks[at];
    let after_bold = at > 0 && !block.blank_before && blocks[at - 1].kind == Kind::Text && blocks[at - 1].is_bold();
    block.kind == Kind::Heading || (block.kind == Kind::Text && block.depth == 0 && block.is_bold() && at + 1 < blocks.len() && !after_bold)
}

/// The lines of a description or a comment: paragraphs, list items and code, in groups. A group starts at a heading or at
/// the empty line the author left, with room above it and little below its heading; lines of a group sit close, and a
/// list has room around it.
pub fn html(blocks: &[Block], names: &Names) -> Node {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        // An empty line right under a heading doesn't part it from what it heads.
        let under_head = groups.last().is_some_and(|group| matches!(group.as_slice(), [only] if is_head(blocks, *only)));
        if groups.is_empty() || is_head(blocks, at) || (block.blank_before && !under_head) {
            groups.push(Vec::new());
        }
        groups.last_mut().expect("a group").push(at);
    }
    let group = |members: &[usize]| {
        let head = is_head(blocks, members[0]).then(|| line(&blocks[members[0]], names));
        let rest = &members[usize::from(head.is_some())..];
        let mut runs: Vec<Node> = Vec::new();
        let mut at = 0;
        while at < rest.len() {
            let kind = blocks[rest[at]].kind;
            // Code is a run of one; text lines and list items run on.
            let len = if kind == Kind::Code { 1 } else { rest[at..].iter().take_while(|member| (blocks[**member].kind == Kind::Item) == (kind == Kind::Item) && blocks[**member].kind != Kind::Code).count() };
            let run = &rest[at..at + len];
            runs.push(match kind {
                Kind::Code => {
                    let code = blocks[run[0]].text();
                    let code = code.strip_prefix('\n').unwrap_or(&code);
                    code_block(code.strip_suffix('\n').unwrap_or(code))
                }
                Kind::Item => gap(stack(), "xs").children(run.iter().map(|member| line(&blocks[*member], names))),
                _ => gap(stack(), "s").children(run.iter().map(|member| line(&blocks[*member], names))),
            });
            at += len;
        }
        let body = (!runs.is_empty()).then(|| gap(stack(), "m").children(runs));
        match head {
            Some(head) => gap(stack(), "xs").child(head).maybe(body),
            None => body.unwrap_or_else(stack),
        }
    };
    gap(stack(), "l").children(groups.iter().map(|members| group(members)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::html::blocks_of;
    use wings_plugin::ui::tree_json;

    fn shape(node: &Value) -> String {
        let text = |node: &Value| -> String { node["children"].as_array().into_iter().flatten().filter_map(|child| child["text"].as_str().or_else(|| child["children"][0]["text"].as_str())).collect() };
        match node["type"].as_str() {
            Some("Stack") => format!("{}[{}]", node["props"]["gap"].as_str().unwrap_or("none"), node["children"].as_array().into_iter().flatten().map(shape).collect::<Vec<_>>().join(" ")),
            Some("Row") => format!("({})", node["children"].as_array().into_iter().flatten().map(text_of).collect::<Vec<_>>().join(" ")),
            _ => text(node),
        }
    }

    fn text_of(node: &Value) -> String {
        node["text"].as_str().map(str::to_owned).unwrap_or_else(|| node["children"].as_array().into_iter().flatten().map(text_of).collect())
    }

    /// The groups, gaps and lines `html` draws for `html`, as `gap[...]` and `(marker line)` for a list item.
    fn drawn(html: &str, names: &Names) -> String {
        shape(&tree_json(self::html(&blocks_of(html), names)))
    }

    /// Every line sat 4 points from the one above, so a heading, a list and the next paragraph all ran together.
    #[test]
    fn a_bold_paragraph_or_a_heading_starts_a_group_with_room_above_and_little_under() {
        let none = Names::new();
        assert_eq!(drawn("<p><b>AC1: Retry</b></p><p>Given a</p><p>When b</p><p><b>AC2: Notice</b></p><p>Given c</p>", &none), "l[xs[AC1: Retry m[s[Given a When b]]] xs[AC2: Notice m[s[Given c]]]]");
        assert_eq!(drawn("<p><b>AC2</b></p><p><b>Given a</b></p><p><b>When b</b></p><p>Then c</p>", &none), "l[xs[AC2 m[s[Given a When b Then c]]]]", "bold lines in a row are not a heading each");
        assert_eq!(drawn("<p>Intro</p><h3>Plan</h3><p>Do it</p>", &none), "l[m[s[Intro]] xs[Plan m[s[Do it]]]]");
        assert_eq!(drawn("<p><b>Given the user</b></p>", &none), "l[m[s[Given the user]]]", "all bold with nothing after it is a plain line");
    }

    #[test]
    fn an_empty_line_is_one_group_gap_and_a_list_has_room_around_it_and_tight_items() {
        let none = Names::new();
        assert_eq!(drawn("<div>a</div><div><br></div><div><br></div><div>b</div>", &none), "l[m[s[a]] m[s[b]]]");
        assert_eq!(drawn("<p><b>AC3</b></p><p><br></p><p>After</p><p><br></p><p>More</p>", &none), "l[xs[AC3 m[s[After]]] m[s[More]]]", "a heading keeps what it heads");
        assert_eq!(drawn("<p>Steps</p><ul><li>one</li><li>two</li></ul><p>After</p>", &none), "l[m[s[Steps] xs[(• one) (• two)] s[After]]]");
    }

    #[test]
    fn a_mention_is_written_with_the_persons_name_or_someone_and_never_the_id() {
        let id = "0f3a9c52-1b7e-4d68-9a21-5c4e8d7b6a10";
        let (comment, markdown) = (format!("<p><a href=\"#\" data-vss-mention=\"version:2.0,{id}\">@Ada</a> hi</p>"), format!("<p>@<{id}> hi</p>"));
        let names = Names::from([(id.to_owned(), "Ada Lovelace".to_owned())]);
        assert_eq!(drawn(&comment, &Names::new()), "l[m[s[@Ada hi]]]");
        assert_eq!(drawn(&markdown, &names), "l[m[s[@Ada Lovelace hi]]]");
        let unknown = drawn(&markdown, &Names::new());
        assert_eq!(unknown, "l[m[s[@someone hi]]]");
        assert_eq!(drawn(&markdown, &Names::from([(id.to_owned(), String::new())])), unknown);
    }
}

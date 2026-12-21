//! Markdown as nodes, as `wings-plugin-ui/native`'s `Markdown` draws it from `markdown.js`'s parser. No HTML is parsed
//! beyond a comment (hidden) and `<details>` (a fold); images show as their alt text, unless `set_image_hook` draws one;
//! only https links are links. Emoji shortcodes stay as written.

use serde_json::json;
use crate::{
    host,
    ui::{Node, card, row, stack, text},
};

#[derive(Debug, PartialEq)]
pub enum Block {
    Heading(usize, String),
    Paragraph(String),
    /// `start` is the first item's number, which a numbered list counts on from, as CommonMark has it.
    List { ordered: bool, start: u64, items: Vec<Item> },
    Code { lang: String, text: String },
    /// What the quote holds, which can be a quote of its own.
    Quote(Vec<Block>),
    Rule,
    Table { head: Vec<String>, rows: Vec<Vec<String>> },
    Details { summary: String, blocks: Vec<Block> },
}

#[derive(Debug, PartialEq)]
pub struct Item {
    pub text: String,
    pub depth: usize,
    pub checked: Option<bool>,
    /// The number the item was written with, for an item of a numbered list. None for a bullet, so a bullet nested
    /// under a numbered item stays in the list and keeps its own mark.
    pub number: Option<u64>,
}

const MAX_DETAILS_DEPTH: usize = 3;
/// Quotes nest this deep, and a deeper `>` is kept as text, so a long run of them can't overflow the stack.
const MAX_QUOTE_DEPTH: usize = 8;

/// A heading's text without its closing hashes (`## Title ##`).
fn heading_text(text: &str) -> &str {
    let t = text.trim_end();
    let without = t.trim_end_matches('#');
    if without.len() < t.len() && !without.is_empty() && without.ends_with(char::is_whitespace) { without.trim_end() } else { t }
}

fn heading_of(line: &str) -> Option<(usize, &str)> {
    let rest = line.trim_start_matches(' ');
    if line.len() - rest.len() > 3 {
        return None;
    }
    let level = rest.bytes().take_while(|b| *b == b'#').count();
    let after = rest.get(level..)?;
    ((1..=6).contains(&level) && after.starts_with(char::is_whitespace)).then(|| (level, heading_text(after.trim_start())))
}

fn fence_of(line: &str) -> Option<(&str, &str)> {
    let t = line.trim_start();
    let mark = if t.starts_with("```") { "```" } else if t.starts_with("~~~") { "~~~" } else { return None };
    let lang = t[3..].trim_start();
    let end = lang.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))).unwrap_or(lang.len());
    Some((mark, &lang[..end]))
}

fn rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    let first = t.chars().next();
    t.len() >= 3 && matches!(first, Some('-' | '*' | '_')) && t.chars().all(|c| Some(c) == first)
}

/// A list item: its indent in columns, its number when it is numbered, and its text.
fn list_item(line: &str) -> Option<(usize, Option<u64>, &str)> {
    let t = line.trim_start();
    let indent = line.len() - t.len();
    let columns = line[..indent].replace('\t', "  ").len();
    if let Some(rest) = t.strip_prefix(['-', '*', '+']) {
        return rest.strip_prefix(char::is_whitespace).map(|rest| (columns, None, rest.trim_start()));
    }
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let rest = t.get(digits..)?.strip_prefix(['.', ')'])?;
    let number = t[..digits].parse().ok()?;
    (digits > 0).then_some(rest)?.strip_prefix(char::is_whitespace).map(|rest| (columns, Some(number), rest.trim_start()))
}

fn ref_definition(line: &str) -> bool {
    let t = line.trim_start();
    if line.len() - t.len() > 3 || !t.starts_with('[') {
        return false;
    }
    match t.find("]:") {
        Some(at) if (2..=201).contains(&at) && !t[1..at].contains('\n') => t[at + 2..].trim_start().chars().next().is_some(),
        _ => false,
    }
}

/// The cells of a table row: split on `|` that isn't escaped as `\|`, outer pipes dropped.
fn split_row(line: &str) -> Vec<String> {
    let mut s = line.trim();
    s = s.strip_prefix('|').unwrap_or(s);
    if s.ends_with('|') && !s.ends_with("\\|") {
        s = &s[..s.len() - 1];
    }
    let (mut cells, mut cell, mut chars) = (Vec::new(), String::new(), s.chars().peekable());
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('\\', Some('|')) => {
                cell.push('|');
                chars.next();
            }
            ('|', _) => cells.push(std::mem::take(&mut cell).trim().to_owned()),
            _ => cell.push(c),
        }
    }
    cells.push(cell.trim().to_owned());
    cells
}

fn delimiter_row(line: &str) -> Option<usize> {
    if !line.contains('-') || (!line.contains('|') && !line.trim().chars().all(|c| matches!(c, ':' | '-'))) {
        return None;
    }
    let cells = split_row(line);
    let ok = cells.iter().all(|c| {
        let t = c.trim_matches(':');
        !t.is_empty() && t.chars().all(|c| c == '-') && c.len() - t.len() <= 2
    });
    ok.then_some(cells.len())
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.to_lowercase().matches(needle).count()
}

pub fn parse_blocks(src: &str, depth: usize) -> Vec<Block> {
    parse(src, depth, 0)
}

fn parse(src: &str, depth: usize, quotes: usize) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut lines: Vec<String> = src.replace("\r\n", "\n").replace('\r', "\n").split('\n').map(str::to_owned).collect();
    let mut paragraph: Vec<String> = Vec::new();
    let flush = |paragraph: &mut Vec<String>, blocks: &mut Vec<Block>| {
        if !paragraph.is_empty() {
            blocks.push(Block::Paragraph(paragraph.join(" ")));
        }
        paragraph.clear();
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].clone();
        if let Some((mark, lang)) = fence_of(&line) {
            flush(&mut paragraph, &mut blocks);
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && lines[i].trim() != mark {
                code.push(lines[i].clone());
                i += 1;
            }
            blocks.push(Block::Code { lang: lang.to_owned(), text: code.join("\n") });
            i += 1;
            continue;
        }
        // An HTML comment shows nothing, not inside inline code. One left open hides the rest, as in HTML.
        if let Some(at) = line.find("<!--").filter(|at| line[..*at].matches('`').count() % 2 == 0) {
            let mut rest = line[at + 4..].to_owned();
            let mut j = i;
            while !rest.contains("-->") && j + 1 < lines.len() {
                j += 1;
                rest.push('\n');
                rest.push_str(&lines[j]);
            }
            let kept = rest.find("-->").map_or("", |close| &rest[close + 3..]);
            lines[j] = format!("{}{kept}", &line[..at]);
            i = j;
            continue;
        }
        if line.trim().is_empty() || ref_definition(&line) {
            flush(&mut paragraph, &mut blocks);
            i += 1;
            continue;
        }
        // ASCII only: `to_lowercase` can change a letter's length, and these offsets are used on the text itself.
        let lower = line.to_ascii_lowercase();
        let tag_at = if depth < MAX_DETAILS_DEPTH { lower.find("<details") } else { None };
        if let Some(at) = tag_at.filter(|at| *at > 0 && !line[..*at].trim().is_empty() && line[..*at].matches('`').count() % 2 == 0) {
            paragraph.push(line[..at].trim().to_owned());
            lines[i] = line[at..].to_owned();
            continue;
        }
        if depth < MAX_DETAILS_DEPTH && lower.trim_start().starts_with("<details") && lower.trim_start()[8..].starts_with(|c: char| c == '>' || c.is_whitespace()) {
            flush(&mut paragraph, &mut blocks);
            let first = &line[line.find('>').map_or(line.len(), |at| at + 1)..];
            let mut body = vec![first.to_owned()];
            let balance = |text: &str| count(text, "<details") as i64 - count(text, "</details>") as i64;
            let mut open = 1 + balance(first);
            while open > 0 && i + 1 < lines.len() {
                i += 1;
                body.push(lines[i].clone());
                open += balance(&lines[i]);
            }
            let mut inner = body.join("\n");
            if open <= 0
                && let Some(close) = inner.to_ascii_lowercase().rfind("</details>")
            {
                inner.truncate(close);
            }
            let low = inner.to_ascii_lowercase();
            let mut summary = "Details".to_owned();
            if let Some(start) = low.find("<summary").filter(|s| low[*s..].contains('>'))
                && let Some(end) = low[start..].find("</summary>")
            {
                let open_end = start + low[start..].find('>').unwrap() + 1;
                if open_end <= start + end {
                    let words = inner[open_end..start + end].split_whitespace().collect::<Vec<_>>().join(" ");
                    if !words.is_empty() {
                        summary = words;
                    }
                    inner.replace_range(start..start + end + "</summary>".len(), "");
                }
            }
            blocks.push(Block::Details { summary, blocks: parse(&inner, depth + 1, quotes) });
            i += 1;
            continue;
        }
        if line.contains('|')
            && let Some(next) = lines.get(i + 1)
            && let Some(columns) = delimiter_row(next)
        {
            let head = split_row(&line);
            if head.len() == columns {
                flush(&mut paragraph, &mut blocks);
                let mut rows = Vec::new();
                let mut j = i + 2;
                while j < lines.len() && !lines[j].trim().is_empty() && lines[j].contains('|') {
                    let cells = split_row(&lines[j]);
                    rows.push((0..columns).map(|c| cells.get(c).cloned().unwrap_or_default()).collect());
                    j += 1;
                }
                blocks.push(Block::Table { head, rows });
                i = j;
                continue;
            }
        }
        if let Some((level, text)) = heading_of(&line) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Heading(level, text.to_owned()));
        } else if rule(&line) {
            flush(&mut paragraph, &mut blocks);
            blocks.push(Block::Rule);
        } else if let Some((columns, number, rest)) = list_item(&line) {
            let ordered = number.is_some();
            flush(&mut paragraph, &mut blocks);
            let (checked, text) = match rest.get(..3).map(|t| t.to_owned()) {
                Some(t) if matches!(t.as_str(), "[ ]" | "[x]" | "[X]") && rest[3..].starts_with(char::is_whitespace) => (Some(t != "[ ]"), rest[3..].trim_start()),
                _ => (None, rest),
            };
            let item = Item { text: text.to_owned(), depth: (columns / 2).min(3), checked, number };
            match blocks.last_mut() {
                // A nested item of the other kind stays in the list it is under.
                Some(Block::List { ordered: o, items, .. }) if *o == ordered || item.depth > 0 => items.push(item),
                _ => blocks.push(Block::List { ordered, start: number.unwrap_or(1), items: vec![item] }),
            }
        } else if quotes < MAX_QUOTE_DEPTH && line.trim_start().starts_with('>') {
            flush(&mut paragraph, &mut blocks);
            // The quote's lines without their mark: a `> >` line is a quote inside it.
            let mut inner = Vec::new();
            while i < lines.len() && let Some(quote) = lines[i].trim_start().strip_prefix('>') {
                inner.push(quote.strip_prefix(' ').unwrap_or(quote).to_owned());
                i += 1;
            }
            blocks.push(Block::Quote(parse(&inner.join("\n"), depth, quotes + 1)));
            continue;
        } else {
            paragraph.push(line.trim().to_owned());
        }
        i += 1;
    }
    flush(&mut paragraph, &mut blocks);
    blocks
}

#[derive(Debug, PartialEq)]
pub enum Span {
    Text(String),
    Code(String),
    Strong(String),
    Em(String),
    Del(String),
    Link { text: String, href: String },
}

/// Only https links are ever opened.
fn safe_href(href: &str) -> bool {
    href.starts_with("https://") && href.len() > 8 && !href.chars().any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`'))
}

/// `[text](target)` at the start of `s` with `open` as its first character: the text, the target and the bytes used.
fn bracketed(s: &str, max_text: usize) -> Option<(&str, &str, usize)> {
    let inner = s.strip_prefix('[')?;
    let close = inner.find(|c| matches!(c, ']' | '[' | '\n'))?;
    if !inner[close..].starts_with("](") || close > max_text {
        return None;
    }
    let rest = &inner[close + 2..];
    let end = rest.find(|c: char| c == ')' || c.is_whitespace())?;
    (rest[end..].starts_with(')') && end <= 2000).then(|| (&inner[..close], &rest[..end], 1 + close + 2 + end + 1))
}

/// Text between `mark`s at the start of `s`: the inside and the bytes used.
fn between<'a>(s: &'a str, mark: &str, stop: &[char]) -> Option<(&'a str, usize)> {
    let inner = s.strip_prefix(mark)?;
    let end = inner.find(|c| stop.contains(&c) || c == '\n')?;
    (end > 0 && inner[end..].starts_with(mark)).then(|| (&inner[..end], mark.len() * 2 + end))
}

pub fn parse_inline(src: &str) -> Vec<Span> {
    parse_inline_images(src).0
}

/// `parse_inline`, and for each image the index of its alt text in the spans and its address.
fn parse_inline_images(src: &str) -> (Vec<Span>, Vec<(usize, String)>) {
    let mut out: Vec<Span> = Vec::new();
    let mut pictures: Vec<(usize, String)> = Vec::new();
    let mut picture: Option<String> = None;
    let mut plain = String::new();
    let mut at = 0;
    let push_text = |out: &mut Vec<Span>, plain: &mut String| {
        if !plain.is_empty() {
            out.push(Span::Text(std::mem::take(plain)));
        }
    };
    while at < src.len() {
        let s = &src[at..];
        let mut used = 0;
        let mut span = None;
        // `[![alt](src)](href)`: a link whose text is the alt.
        if s.starts_with("[!")
            && let Some((alt, _, n)) = bracketed(&s[2..], 200)
            && let Some(rest) = s[2 + n..].strip_prefix("](")
            && let Some(end) = rest.find(')')
            && end >= 1
            && !rest[..end].contains(char::is_whitespace)
        {
            let href = &rest[..end];
            used = 2 + n + 2 + end + 1;
            span = Some(if safe_href(href) { Span::Link { text: if alt.is_empty() { href.to_owned() } else { alt.to_owned() }, href: href.to_owned() } } else { Span::Text(alt.to_owned()) });
        }
        if span.is_none()
            && let Some(rest) = s.strip_prefix('!')
            && let Some((alt, address, n)) = bracketed(rest, 200)
        {
            used = 1 + n;
            picture = Some(address.to_owned());
            span = Some(Span::Text(alt.to_owned()));
        }
        if span.is_none()
            && let Some((label, href, n)) = bracketed(s, 200)
            && !label.is_empty()
            && !href.is_empty()
        {
            used = n;
            span = Some(if safe_href(href) { Span::Link { text: label.to_owned(), href: href.to_owned() } } else { Span::Text(label.to_owned()) });
        }
        if span.is_none()
            && let Some((code, n)) = between(s, "`", &['`'])
        {
            used = n;
            span = Some(Span::Code(code.to_owned()));
        }
        if span.is_none()
            && let Some((inner, n)) = between(s, "**", &['*'])
        {
            used = n;
            span = Some(Span::Strong(inner.to_owned()));
        }
        if span.is_none()
            && let Some((inner, n)) = between(s, "~~", &['~'])
        {
            used = n;
            span = Some(Span::Del(inner.to_owned()));
        }
        if span.is_none()
            && let Some(inner) = s.strip_prefix('*')
            && !inner.starts_with(char::is_whitespace)
            && let Some(end) = inner.find(['*', '\n'])
            && end > 0
            && inner[end..].starts_with('*')
        {
            used = end + 2;
            span = Some(Span::Em(inner[..end].to_owned()));
        }
        if span.is_none() && s.starts_with("https://") {
            let end = s.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | ')' | ']')).unwrap_or(s.len());
            let url = s[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
            if url.len() > 8 {
                used = url.len();
                span = Some(if safe_href(url) { Span::Link { text: url.to_owned(), href: url.to_owned() } } else { Span::Text(url.to_owned()) });
            }
        }
        match span {
            Some(span) => {
                push_text(&mut out, &mut plain);
                if let Some(address) = picture.take() {
                    pictures.push((out.len(), address));
                }
                out.push(span);
                at += used;
            }
            None => {
                let c = s.chars().next().unwrap();
                plain.push(c);
                at += c.len_utf8();
            }
        }
    }
    push_text(&mut out, &mut plain);
    (out, pictures)
}

thread_local! {
    static LINK_HOOK: std::cell::RefCell<Option<std::rc::Rc<dyn Fn(&str) -> bool>>> = const { std::cell::RefCell::new(None) };
    static LINK_CARD: std::cell::RefCell<Option<std::rc::Rc<dyn Fn(&str) -> Option<Node>>>> = const { std::cell::RefCell::new(None) };
    static IMAGE_HOOK: std::cell::RefCell<Option<std::rc::Rc<dyn Fn(&str, &str) -> Option<Node>>>> = const { std::cell::RefCell::new(None) };
}

/// Lets the page draw the pictures of the Markdown `markdown` draws: `hook` gets an image's address and alt text and
/// returns the node to draw in its place (an `ui::image` of a picture it holds), or None to keep the alt text, which is
/// what every image is without a hook, and what one that is still loading or can't be had stays. The picture goes on a
/// line of its own, between the text before and after it. `hook` runs as the page draws, so it only looks up what the
/// page has already fetched (`image_sources` lists the addresses to fetch).
pub fn set_image_hook(hook: impl Fn(&str, &str) -> Option<Node> + 'static) {
    IMAGE_HOOK.with(|slot| *slot.borrow_mut() = Some(std::rc::Rc::new(hook)));
}

/// The address of each image in `source`, in order and once each, outside code: what a page fetches for `set_image_hook`.
pub fn image_sources(source: &str) -> Vec<String> {
    fn walk(blocks: &[Block], found: &mut Vec<String>) {
        fn inline(found: &mut Vec<String>, text: &str) {
            for (_, address) in parse_inline_images(text).1 {
                if !found.contains(&address) {
                    found.push(address);
                }
            }
        }
        for block in blocks {
            match block {
                Block::Heading(_, text) | Block::Paragraph(text) => inline(found, text),
                Block::List { items, .. } => items.iter().for_each(|item| inline(found, &item.text)),
                Block::Table { head, rows } => head.iter().chain(rows.iter().flatten()).for_each(|cell| inline(found, cell)),
                Block::Quote(blocks) | Block::Details { blocks, .. } => walk(blocks, found),
                Block::Code { .. } | Block::Rule => {}
            }
        }
    }
    let mut found = Vec::new();
    walk(&parse_blocks(source, 0), &mut found);
    found
}

/// Gives a link in the Markdown `markdown` draws a card of what it points to, which Wings shows while the pointer rests on
/// the link (`hover_card`, 300 wide): `card` gets the address and returns what the card shows, or None for a plain link.
/// A Wings before 0.2.228 lays a line with such a link out as boxes, so a plugin that sets it needs that version.
pub fn set_link_card(card: impl Fn(&str) -> Option<Node> + 'static) {
    LINK_CARD.with(|slot| *slot.borrow_mut() = Some(std::rc::Rc::new(card)));
}

/// Lets the page answer a click on a link in the Markdown `markdown` draws before Wings' default of opening it in the
/// system browser: `hook` gets the address and returns true when it handled the click. Without one every link opens as
/// before.
pub fn set_link_hook(hook: impl Fn(&str) -> bool + 'static) {
    LINK_HOOK.with(|slot| *slot.borrow_mut() = Some(std::rc::Rc::new(hook)));
}

fn open_link(href: String) -> impl Fn(&serde_json::Value) {
    move |_| {
        let hook = LINK_HOOK.with(|slot| slot.borrow().clone());
        if hook.is_some_and(|hook| hook(&href)) {
            return;
        }
        drop(host::call("openUrl", json!({ "url": href })))
    }
}

fn spans(source: &str) -> Node {
    let (parts, pictures) = parse_inline_images(source);
    let hook = IMAGE_HOOK.with(|slot| slot.borrow().clone());
    let mut line = Node::new("Text").prop("grow", true);
    // Lines and pictures, when a picture is drawn: a picture can't sit inside a line of text.
    let mut lines: Vec<Node> = Vec::new();
    let mut filled = false;
    for (at, span) in parts.into_iter().enumerate() {
        let picture = match (&hook, &span, pictures.iter().find(|(index, _)| *index == at)) {
            (Some(hook), Span::Text(alt), Some((_, address))) => hook(address, alt),
            _ => None,
        };
        if let Some(picture) = picture {
            if filled {
                lines.push(std::mem::replace(&mut line, Node::new("Text").prop("grow", true)));
                filled = false;
            }
            lines.push(picture);
            continue;
        }
        // A line that starts after a picture starts at its first word, not at the space that followed the picture.
        let span = match span {
            Span::Text(t) if !filled && !lines.is_empty() => Span::Text(t.trim_start().to_owned()),
            span => span,
        };
        if matches!(&span, Span::Text(t) if t.is_empty()) {
            continue;
        }
        filled = true;
        line = match span {
            Span::Text(t) => line.text(t),
            Span::Em(t) => line.child(Node::new("Text").prop("italic", true).text(t)),
            Span::Code(t) => line.child(Node::new("Text").prop("mono", true).text(t)),
            Span::Strong(t) => line.child(Node::new("Text").prop("weight", "strong").text(t)),
            Span::Del(t) => line.child(Node::new("Text").prop("tone", "muted").prop("strike", true).text(t)),
            // `href` tells Wings the address, for a right-click on it.
            Span::Link { text, href } => {
                let card = LINK_CARD.with(|slot| slot.borrow().clone()).and_then(|card| card(&href));
                let link = Node::new("Text").prop("href", href.as_str()).on("onClick", open_link(href)).text(text);
                line.child(match card {
                    Some(card) => crate::ui::hover_card(link, card, 300),
                    None => link,
                })
            }
        };
    }
    if lines.is_empty() {
        return line;
    }
    if filled {
        lines.push(line);
    }
    stack().prop("gap", "s").children(lines)
}

/// Lines of code in a card, one monospace row each.
pub fn code_block(code: &str) -> Node {
    let rows = code.split('\n').map(|line| row().prop("gap", "m").prop("align", "baseline").child(text(if line.is_empty() { " " } else { line }).prop("mono", true).prop("size", "small").prop("grow", true)));
    card().child(stack().prop("gap", "none").children(rows))
}

/// Lines of code in one box that Wings colours as `language`, a Markdown fence's name (`rust`) or a file's extension
/// (`ts`); one it has no grammar for stays plain. Unlike `code_block` it is a single node however long the code, and an
/// older Wings leaves it out, so a plugin that uses it needs Wings 0.2.45.
pub fn highlighted_code(code: &str, language: &str) -> Node {
    Node::new("Code").prop("code", code).prop("language", language)
}

/// `code` as one band of a change in a diff, from `highlighted_code`: `tone` `"danger"` for the lines taken out, drawn as a
/// red band, and `"success"` for the lines put in after them, a green one. The two bands of one change share `pair`, a
/// name no other change on the page has, wherever they sit (one under the other, or side by side), and Wings marks the
/// words that changed between their lines as its diff viewer does. The first `gutter` characters of each line (its numbers
/// and `+` or `−`) are left out when the lines are compared. A band of unchanged lines between them is `highlighted_code`
/// with `variant: "band"`. An older Wings draws the bands with no words marked; the marks need Wings 0.2.188.
pub fn diff_band(code: &str, language: &str, tone: &str, pair: &str, gutter: usize) -> Node {
    highlighted_code(code, language).prop("tone", tone).prop("pair", pair).prop("gutter", gutter)
}

/// A diagram Wings draws from its source: `kind` is `"mermaid"` (flowcharts, sequence, class, state, ER, gantt and pie
/// diagrams). The app lays it out and draws it in its own colours, with a "Show source" fold under it, and shows the source
/// as code with a note when it can't be drawn. An older Wings leaves the node out, so a plugin that uses it, or the
/// Markdown a fence of `mermaid` turns into one, needs Wings 0.2.150.
pub fn diagram(source: &str, kind: &str) -> Node {
    Node::new("Diagram").prop("kind", kind).prop("source", source)
}

fn node_of(block: &Block) -> Node {
    match block {
        Block::Heading(level, t) => heading_node(*level, spans(t)),
        Block::Paragraph(t) => spans(t),
        Block::List { start, items, .. } => list_node(*start, items, spans),
        Block::Code { lang, text: code } if lang.split_whitespace().next().is_some_and(|name| name.eq_ignore_ascii_case("mermaid")) => diagram(code, "mermaid"),
        Block::Code { lang, text: code } => highlighted_code(code, lang).prop("scroll", true),
        Block::Quote(blocks) => quote_node(blocks, node_of),
        Block::Rule => text("────────────────").prop("tone", "muted"),
        Block::Table { head, rows } => crate::ui::table(
            std::iter::once(row().children(head.iter().map(|c| spans(c).prop("tone", "muted").prop("size", "small").prop("weight", "strong"))))
                .chain(rows.iter().map(|r| row().children(r.iter().map(|c| spans(c))))),
        ),
        Block::Details { summary, blocks } => {
            let body = stack().prop("gap", "m").children(blocks.iter().map(node_of));
            Node::new("Disclosure").child(Node::new("Slot").prop("name", "summary").child(spans(summary))).child(Node::new("Slot").prop("name", "body").child(body))
        }
    }
}

/// A heading's line at the size of its level, in a box that holds the space above it (`gap_above`).
pub fn heading_node(level: usize, line: Node) -> Node {
    stack().child(line.prop("weight", "strong").prop("size", match level { 1 => "large", 2 => "field", 3 => "normal", _ => "small" }))
}

/// The blocks of a column, a heading with room above it unless it is the first.
pub fn gap_above(blocks: &[Block], nodes: Vec<Node>) -> Vec<Node> {
    nodes.into_iter().enumerate().map(|(at, node)| if at > 0 && matches!(blocks[at], Block::Heading(..)) { node.prop("pt", 8) } else { node }).collect()
}

/// A quote: a bar down its left edge round what it holds, in the muted tone, a quote inside it with a bar of its own. Its
/// paragraphs are as far apart as the ones around it.
pub fn quote_node(blocks: &[Block], draw: impl Fn(&Block) -> Node) -> Node {
    crate::ui::quote([stack().prop("gap", "m").children(blocks.iter().map(|block| draw(block).prop("tone", "muted")))])
}

/// A list's items, each a row of its mark and its words (`line` draws the words), set in by its depth. A numbered list
/// counts on from `start`, and a numbered item nested under another counts from the number it was written with.
pub fn list_node(start: u64, items: &[Item], line: impl Fn(&str) -> Node) -> Node {
    let mut counts = [0u64; 4];
    stack().prop("gap", "xs").children(items.iter().map(|item| {
        counts[item.depth + 1..].iter_mut().for_each(|count| *count = 0);
        let mark = match (item.checked, item.number) {
            (Some(done), _) => Node::new("Checkbox").prop("checked", done).prop("disabled", true),
            (None, Some(number)) => {
                let at = if counts[item.depth] > 0 { counts[item.depth] + 1 } else if item.depth == 0 { start } else { number };
                counts[item.depth] = at;
                text(format!("{at}.")).prop("tone", "muted")
            }
            (None, None) => {
                counts[item.depth] = 0;
                text("\u{2022}").prop("tone", "muted")
            }
        };
        row().prop("gap", "s").prop("align", "start").child(stack().prop("width", item.depth * 16)).child(mark).child(line(&item.text))
    }))
}

/// `source` as a column of blocks.
pub fn markdown(source: &str) -> Node {
    let blocks = parse_blocks(source, 0);
    // A copy of it is Markdown again.
    stack().prop("gap", "m").prop("markdown", true).children(gap_above(&blocks, blocks.iter().map(node_of).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A description is someone else's text. A fold was looked for in a lowercased copy and cut in the original, and
    /// lowercasing can change a letter's length ("İ" grows by a byte), so text like this stopped the page.
    #[test]
    fn a_fold_after_letters_that_change_length_in_lowercase_is_read_without_a_panic() {
        assert_eq!(
            parse_blocks("İİİé <details><summary>İİ More</summary>\nBody é\n</details>", 0),
            [Block::Paragraph("İİİé".into()), Block::Details { summary: "İİ More".into(), blocks: vec![Block::Paragraph("Body é".into())] }]
        );
    }

    #[test]
    fn a_numbered_list_counts_on_from_its_first_number() {
        assert!(matches!(&parse_blocks("2. two\n3. three", 0)[0], Block::List { ordered: true, start: 2, items } if items.len() == 2));
        assert!(matches!(&parse_blocks("- a", 0)[0], Block::List { ordered: false, start: 1, .. }));
    }

    #[test]
    fn a_quote_inside_a_quote_is_a_quote_of_its_own() {
        assert_eq!(
            parse_blocks("> outer\n> > inner\n> more", 0),
            [Block::Quote(vec![Block::Paragraph("outer".into()), Block::Quote(vec![Block::Paragraph("inner".into())]), Block::Paragraph("more".into())])]
        );
    }

    #[test]
    fn a_long_run_of_quote_marks_stops_nesting_and_keeps_the_rest_as_text() {
        let parsed = parse_blocks(&format!("{} deep", ">".repeat(100_000)), 0);
        let mut blocks = parsed.as_slice();
        for _ in 0..MAX_QUOTE_DEPTH {
            let [Block::Quote(inner)] = blocks else { panic!("expected a quote: {blocks:?}") };
            blocks = inner;
        }
        assert!(matches!(blocks, [Block::Paragraph(text)] if text.ends_with("> deep")));
        markdown(&format!("{} deep", ">".repeat(100_000)));
    }

    #[test]
    fn a_bullet_nested_under_a_numbered_item_stays_in_its_list_and_the_numbers_go_on() {
        let blocks = parse_blocks("1. one\n2. two\n   - nested\n3. three", 0);
        assert_eq!(blocks.len(), 1, "{blocks:?}");
        let Block::List { items, start, .. } = &blocks[0] else { panic!("{blocks:?}") };
        assert_eq!(items.iter().map(|item| (item.depth, item.number)).collect::<Vec<_>>(), [(0, Some(1)), (0, Some(2)), (1, None), (0, Some(3))]);
        let json = crate::ui::tree_json(list_node(*start, items, |words| text(words))).to_string();
        let at = |mark: &str| json.find(mark).unwrap_or_else(|| panic!("{mark} in {json}"));
        assert!(at("\"1.\"") < at("\"2.\"") && at("\"2.\"") < at("\u{2022}") && at("\u{2022}") < at("\"3.\""), "{json}");
    }

    #[test]
    fn a_link_the_card_hook_knows_is_in_a_hover_card_and_any_other_stays_a_plain_link() {
        set_link_card(|href| href.ends_with("/pull/1").then(|| text("PR one")));
        let line = crate::ui::tree_json(spans("see https://a.example/o/r/pull/1 and https://a.example/docs"));
        let kinds: Vec<&str> = line["children"].as_array().unwrap().iter().map(|child| child["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["#text", "HoverCard", "#text", "Text"], "{line}");
        let card = line["children"][1].to_string();
        assert!(card.contains("/pull/1") && card.contains("PR one") && !card.contains("/docs"), "{card}");
    }

    #[test]
    fn emphasis_is_italic_and_strikethrough_is_struck() {
        let line = spans("*a* ~~b~~");
        let json = crate::ui::tree_json(line).to_string();
        assert!(json.contains("\"italic\":true") && json.contains("\"strike\":true"), "{json}");
    }

    #[test]
    fn blocks_are_read_as_the_desktop_parser_reads_them() {
        let blocks = parse_blocks("# Title\n\nSome **bold** text\nsecond line\n\n- one\n- [x] two\n\n```rs\nlet a = 1;\n```\n<!-- hidden -->\n> quoted\n[KEY]: tracking\n", 0);
        assert_eq!(blocks[0], Block::Heading(1, "Title".into()));
        assert_eq!(blocks[1], Block::Paragraph("Some **bold** text second line".into()));
        assert!(matches!(&blocks[2], Block::List { ordered: false, items, .. } if items.len() == 2 && items[1].checked == Some(true)));
        assert_eq!(blocks[3], Block::Code { lang: "rs".into(), text: "let a = 1;".into() });
        assert_eq!(blocks[4], Block::Quote(vec![Block::Paragraph("quoted".into())]));
        assert_eq!(blocks.len(), 5);
    }

    /// A quote's bar is drawn by the box (`quote: true`), so no node of it holds the bar glyph a selection would copy.
    #[test]
    fn a_quote_is_a_quote_box_and_holds_no_bar_character() {
        let node = markdown("> quoted\nmore");
        let json = crate::ui::tree_json(node).to_string();
        assert!(json.contains("\"quote\":true"), "{json}");
        assert!(!json.contains('\u{258e}'), "{json}");
    }

    /// A quote's paragraphs are set apart as the page's are, not run together.
    #[test]
    fn a_quotes_paragraphs_are_as_far_apart_as_the_pages() {
        let json = crate::ui::tree_json(markdown("> first\n>\n> second")).to_string();
        assert!(json.contains("\"gap\":\"m\""), "{json}");
        assert!(!json.contains("\"gap\":\"xs\""), "{json}");
    }

    /// A fence of `mermaid` is a diagram Wings draws, with the source for its "Show source"; any other fence stays code.
    #[test]
    fn a_mermaid_fence_is_a_diagram_node_and_another_fence_is_code() {
        let json = crate::ui::tree_json(markdown("```mermaid\nflowchart LR\n  A --> B\n```\n\n```Mermaid title\npie\n```\n\n```rs\nlet a = 1;\n```")).to_string();
        assert_eq!(json.matches("\"type\":\"Diagram\"").count(), 2, "{json}");
        assert!(json.contains("\"kind\":\"mermaid\"") && json.contains("flowchart LR\\n  A --> B"), "{json}");
        assert_eq!(json.matches("\"type\":\"Code\"").count(), 1, "{json}");
    }

    #[test]
    fn a_table_and_a_fold_are_blocks_of_their_own() {
        let blocks = parse_blocks("| a | b |\n| - | - |\n| 1 | 2 |\n\n<details>\n<summary>More</summary>\n\nInside\n</details>", 0);
        assert_eq!(blocks[0], Block::Table { head: vec!["a".into(), "b".into()], rows: vec![vec!["1".into(), "2".into()]] });
        assert!(matches!(&blocks[1], Block::Details { summary, blocks } if summary == "More" && blocks == &[Block::Paragraph("Inside".into())]));
    }

    #[test]
    fn a_picture_the_hook_gives_replaces_its_alt_text_on_a_line_of_its_own_and_the_rest_keeps_the_alt_text() {
        let hook = |address: &str, _alt: &str| (address == "https://a.example/p.png").then(|| Node::new("Image").prop("src", "p"));
        assert_eq!(image_sources("one ![a](https://a.example/p.png) two\n\n- ![b](https://a.example/q.png) ![a](https://a.example/p.png)\n\n```\n![c](https://a.example/r.png)\n```"), ["https://a.example/p.png", "https://a.example/q.png"]);
        let plain = crate::ui::tree_json(markdown("one ![a](https://a.example/p.png) two"));
        assert!(!plain.to_string().contains("Image"), "no hook, no picture: {plain}");
        set_image_hook(hook);
        let drawn = crate::ui::tree_json(markdown("one ![a](https://a.example/p.png) two ![b](https://a.example/q.png)")).to_string();
        assert_eq!(drawn.matches("\"Image\"").count(), 1, "{drawn}");
        assert!(drawn.contains("one ") && drawn.contains("\"two \"") && drawn.contains("\"b\""), "the text around it, from its first word, and the picture left out stay: {drawn}");
        assert!(drawn.find("one ").unwrap() < drawn.find("Image").unwrap() && drawn.find("Image").unwrap() < drawn.find("two ").unwrap(), "{drawn}");
        IMAGE_HOOK.with(|slot| *slot.borrow_mut() = None);
    }

    #[test]
    fn only_https_links_are_links_and_images_are_their_alt_text() {
        assert_eq!(
            parse_inline("see [docs](https://a.example/x) and [bad](javascript:alert) ![pic](https://a.example/p.png) `code` https://b.example/y."),
            [
                Span::Text("see ".into()),
                Span::Link { text: "docs".into(), href: "https://a.example/x".into() },
                Span::Text(" and ".into()),
                Span::Text("bad".into()),
                Span::Text(" ".into()),
                Span::Text("pic".into()),
                Span::Text(" ".into()),
                Span::Code("code".into()),
                Span::Text(" ".into()),
                Span::Link { text: "https://b.example/y".into(), href: "https://b.example/y".into() },
                Span::Text(".".into()),
            ]
        );
    }
}

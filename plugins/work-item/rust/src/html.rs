//! The HTML Azure DevOps keeps for a description or a comment, read without a DOM: a short tokenizer reads the tags, and
//! a short list of tags becomes lines of text with their looks. Attributes aren't kept, except a link's `href` to an
//! https address, and a bare one is a link too. A mention, a comment's `@Name`, keeps the person's id, and so does a bare `@<id>` (what a Markdown comment
//! holds), so the page can write the name.

/// Tags dropped with everything inside them.
const DROP: [&str; 15] = ["script", "style", "iframe", "object", "embed", "svg", "math", "template", "noscript", "form", "button", "select", "textarea", "head", "title"];
/// Tags that start a new line of their own.
const BLOCK: [&str; 14] = ["p", "div", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "tr", "table", "thead", "tbody", "section"];
const VOID: [&str; 8] = ["br", "img", "hr", "input", "meta", "link", "wbr", "col"];
/// What `permissions.openUrl` allows, so a link to anywhere else stays text.
const OPENABLE: &str = "https://";
const MAX_DEPTH: usize = 40;

struct El {
    tag: String,
    attrs: String,
    children: Vec<Node>,
}

enum Node {
    El(El),
    Text(String),
}

fn decode(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest.find(';').map(|end| &rest[1..end]).filter(|name| !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'#'));
        let decoded = entity.and_then(|name| match name.strip_prefix('#') {
            None => match name.to_lowercase().as_str() {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                _ => None,
            },
            Some(number) => {
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) if !hex.is_empty() => u32::from_str_radix(hex, 16).ok(),
                    Some(_) => None,
                    None => number.parse().ok(),
                };
                code.filter(|code| *code > 0).and_then(char::from_u32)
            }
        });
        match (decoded, entity) {
            (Some(c), Some(name)) => {
                out.push(c);
                rest = &rest[name.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

enum Token<'a> {
    Text(&'a str),
    Open { name: &'a str, attrs: &'a str },
    Close(&'a str),
}

/// The tags and text of `html`: a comment is skipped, and a `<` that starts no tag is text.
fn tokens(html: &str) -> Vec<Token<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < html.len() {
        let rest = &html[at..];
        if !rest.starts_with('<') {
            let end = rest.find('<').unwrap_or(rest.len());
            out.push(Token::Text(&rest[..end]));
            at += end;
        } else if rest.starts_with("<!--") && let Some(end) = rest[4..].find("-->") {
            at += 4 + end + 3;
        } else if let Some(len) = bracketed_id(rest).map(|_| 38)
            .filter(|_| html[..at].ends_with('@') && matches!(out.last(), Some(Token::Text(_))))
        {
            // `@<id>` in a Markdown comment is no tag, whatever letter the id starts with: the text joins the `@` before it,
            // which is the last text's end, as a tag or a comment between them would end in `>`.
            let Some(Token::Text(before)) = out.pop() else { unreachable!("a text") };
            out.push(Token::Text(&html[at - before.len()..at + len]));
            at += len;
        } else if let Some((token, len)) = tag(rest) {
            out.push(token);
            at += len;
        } else {
            out.push(Token::Text("<"));
            at += 1;
        }
    }
    out
}

/// Whether `rest` starts with `<id>`.
fn bracketed_id(rest: &str) -> Option<()> {
    let id = rest.strip_prefix('<')?.get(..36)?;
    (is_id(id) && rest[37..].starts_with('>')).then_some(())
}

/// An Azure DevOps identity id: 8-4-4-4-12 hex digits.
pub fn is_id(text: &str) -> bool {
    text.len() == 36 && text.bytes().enumerate().all(|(at, b)| if [8, 13, 18, 23].contains(&at) { b == b'-' } else { b.is_ascii_hexdigit() })
}

/// The id a mention names: `@id`, `@<id>`, or none for a name.
pub fn mention_id(text: &str) -> Option<String> {
    let id = text.trim().strip_prefix('@')?.trim_matches(['<', '>']);
    is_id(id).then(|| id.to_lowercase())
}

/// A tag at the start of `rest`, `<name attrs>` or `</name attrs>`, and its length.
fn tag(rest: &str) -> Option<(Token<'_>, usize)> {
    let end = rest.find('>')?;
    let inner = &rest[1..end];
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(inner) => (true, inner),
        None => (false, inner),
    };
    if !inner.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let name_len = inner.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(inner.len());
    let (name, attrs) = inner.split_at(name_len);
    Some((if closing { Token::Close(name) } else { Token::Open { name, attrs } }, end + 1))
}

/// The tags of `html` as a tree. A close tag with no open one is ignored, and one closes every tag opened inside it.
fn parse(html: &str) -> Vec<Node> {
    let mut open = vec![El { tag: "#root".into(), attrs: String::new(), children: Vec::new() }];
    // Closes the element on top of the stack into the one under it.
    fn close_top(open: &mut Vec<El>) {
        let el = open.pop().expect("an open element");
        open.last_mut().expect("the root").children.push(Node::El(el));
    }
    for token in tokens(html) {
        match token {
            Token::Text(text) => open.last_mut().unwrap().children.push(Node::Text(decode(text))),
            Token::Close(name) => {
                let name = name.to_lowercase();
                if let Some(at) = open.iter().rposition(|el| el.tag == name).filter(|at| *at > 0) {
                    while open.len() > at {
                        close_top(&mut open);
                    }
                }
            }
            Token::Open { name, attrs } => {
                let el = El { tag: name.to_lowercase(), attrs: attrs.to_owned(), children: Vec::new() };
                if !VOID.contains(&el.tag.as_str()) && !attrs.trim_end().ends_with('/') && open.len() < MAX_DEPTH {
                    open.push(el);
                } else {
                    open.last_mut().unwrap().children.push(Node::El(el));
                }
            }
        }
    }
    while open.len() > 1 {
        close_top(&mut open);
    }
    open.pop().unwrap().children
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Look {
    pub strong: bool,
    pub mono: bool,
    pub muted: bool,
    pub italic: bool,
    pub strike: bool,
    pub href: Option<String>,
    /// The id of the person a mention names.
    pub mention: Option<String>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Span {
    pub look: Look,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Text,
    Heading,
    Item,
    Code,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Block {
    pub kind: Kind,
    pub spans: Vec<Span>,
    pub depth: usize,
    pub marker: Option<String>,
    /// The author left an empty line, or paragraph, above it.
    pub blank_before: bool,
}

impl Block {
    /// Whether the whole line is bold, as a heading the author made by hand.
    pub fn is_bold(&self) -> bool {
        let mut words = self.spans.iter().filter(|span| !span.text.trim().is_empty()).peekable();
        words.peek().is_some() && words.all(|span| span.look.strong)
    }

    pub fn text(&self) -> String {
        self.spans.iter().map(|span| span.text.as_str()).collect()
    }
}

fn href_of(attrs: &str) -> Option<String> {
    // ASCII only: `to_lowercase` can change a letter's length, and `at` is used on `attrs` itself.
    let at = attrs.to_ascii_lowercase().find("href")?;
    let rest = attrs[at + 4..].trim_start().strip_prefix('=')?.trim_start();
    let raw = match rest.chars().next()? {
        quote @ ('"' | '\'') => rest[1..].split(quote).next()?,
        _ => rest.split(|c: char| c.is_whitespace() || c == '>').next()?,
    };
    let url = decode(raw);
    let url = url.trim();
    let path = url.get(OPENABLE.len()..).filter(|path| !path.is_empty())?;
    url.get(..OPENABLE.len())?.eq_ignore_ascii_case(OPENABLE).then(|| format!("{OPENABLE}{path}"))
}

/// The id in an attribute `data-vss-mention="version:2.0,<id>"`.
fn mention_of(attrs: &str) -> Option<String> {
    let at = attrs.to_ascii_lowercase().find("data-vss-mention")?;
    let rest = attrs[at + 16..].trim_start().strip_prefix('=')?.trim_start();
    let raw = match rest.chars().next()? {
        quote @ ('"' | '\'') => rest[1..].split(quote).next()?,
        _ => rest.split(|c: char| c.is_whitespace() || c == '>').next()?,
    };
    let id = decode(raw).rsplit(',').next()?.trim().to_lowercase();
    is_id(&id).then_some(id)
}

/// The people the mentions in `blocks` name by id, with the name when the author's text has one (`@Ada`), else none.
pub fn mentions(blocks: &[Block]) -> Vec<(String, Option<String>)> {
    let spans = blocks.iter().flat_map(|block| &block.spans);
    spans.filter_map(|span| Some((span.look.mention.clone()?, mention_id(&span.text).is_none().then(|| span.text.trim().trim_start_matches('@').to_owned()).filter(|name| !name.is_empty())))).collect()
}

/// What a piece of text is: words, a person's id after `@`, or a web address.
enum Piece<'a> {
    Words(&'a str),
    Mention(String),
    Url(&'a str),
}

/// A web address at the start of `text`, without the punctuation that ends a sentence after it.
fn url_at(text: &str) -> Option<&str> {
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    let url = text[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'', '"']);
    (text.starts_with("https://") && url.len() > "https://".len()).then_some(url)
}

/// An `@id` or `@<id>` at the start of `text`, and its length.
fn id_at(text: &str) -> Option<(String, usize)> {
    let rest = text.strip_prefix('@')?;
    if let Some(inner) = rest.strip_prefix('<') {
        let id = inner.get(..36)?;
        return (is_id(id) && inner[36..].starts_with('>')).then(|| (id.to_lowercase(), 39));
    }
    let id = rest.get(..36)?;
    is_id(id).then(|| (id.to_lowercase(), 37))
}

fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let (mut from, mut at) = (0, 0);
    while at < text.len() {
        let found = if text[at..].starts_with('@') {
            id_at(&text[at..]).map(|(id, len)| (Piece::Mention(id), len))
        } else if text[at..].starts_with("https://") && !text[..at].ends_with(|c: char| c.is_alphanumeric()) {
            url_at(&text[at..]).map(|url| (Piece::Url(url), url.len()))
        } else {
            None
        };
        match found {
            Some((piece, len)) => {
                if from < at {
                    out.push(Piece::Words(&text[from..at]));
                }
                out.push(piece);
                at += len;
                from = at;
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    if from < text.len() {
        out.push(Piece::Words(&text[from..]));
    }
    out
}

fn alt_of(attrs: &str) -> Option<String> {
    let at = attrs.to_ascii_lowercase().find("alt")?;
    let rest = attrs[at + 3..].trim_start().strip_prefix('=')?.trim_start().strip_prefix('"')?;
    Some(decode(rest.split('"').next()?))
}

struct Walker {
    blocks: Vec<Block>,
    line: Block,
    /// An empty line or paragraph came since the last block.
    blank: bool,
}

impl Walker {
    fn new_line(kind: Kind, depth: usize, marker: Option<String>) -> Block {
        Block { kind, spans: Vec::new(), depth, marker, blank_before: false }
    }

    /// Ends the line, keeping it when it says something, and starts `next`, a text line of the same depth by default.
    fn end(&mut self, next: Option<Block>) {
        let next = next.unwrap_or_else(|| Self::new_line(Kind::Text, self.line.depth, None));
        let mut line = std::mem::replace(&mut self.line, next);
        if line.spans.iter().any(|span| !span.text.trim().is_empty()) || line.kind == Kind::Code {
            line.blank_before = std::mem::take(&mut self.blank) && !self.blocks.is_empty();
            self.blocks.push(line);
        }
    }

    fn push(&mut self, look: &Look, text: String) {
        self.line.spans.push(Span { look: look.clone(), text });
    }

    fn line_is_empty(&self) -> bool {
        self.line.spans.iter().all(|span| span.text.trim().is_empty())
    }

    /// Words, with a mention and a bare web address told apart from them.
    fn push_text(&mut self, look: &Look, text: &str) {
        if look.href.is_some() || look.mention.is_some() || look.mono {
            return self.push(look, text.to_owned());
        }
        for piece in pieces(text) {
            match piece {
                Piece::Words(words) => self.push(look, words.to_owned()),
                Piece::Mention(id) => self.push(&Look { mention: Some(id.clone()), ..look.clone() }, format!("@{id}")),
                Piece::Url(url) => self.push(&Look { href: Some(url.to_owned()), ..look.clone() }, url.to_owned()),
            }
        }
    }

    fn walk(&mut self, node: &Node, look: &Look, depth: usize, pre: bool) {
        let el = match node {
            Node::Text(text) => {
                let text = if pre { text.clone() } else { collapse(text) };
                if pre {
                    self.push(look, text);
                } else if !text.is_empty() {
                    self.push_text(look, &text);
                }
                return;
            }
            Node::El(el) => el,
        };
        let tag = el.tag.as_str();
        if DROP.contains(&tag) {
            return;
        }
        if tag == "br" {
            if pre {
                return self.push(look, "\n".into());
            }
            self.blank |= self.line_is_empty();
            return self.end(None);
        }
        if tag == "img" {
            let alt = alt_of(&el.attrs).map(|alt| format!(": {alt}")).unwrap_or_default();
            return self.line.spans.push(Span { look: Look { muted: true, ..Look::default() }, text: format!("[image{alt}]") });
        }
        if tag == "pre" {
            self.end(Some(Self::new_line(Kind::Code, depth, None)));
            el.children.iter().for_each(|child| self.walk(child, look, depth, true));
            return self.end(None);
        }
        if tag == "ul" || tag == "ol" {
            self.end(None);
            let mut n = 0;
            for child in &el.children {
                match child {
                    Node::El(item) if item.tag == "li" => {
                        n += 1;
                        let marker = if tag == "ol" { format!("{n}.") } else { "•".to_owned() };
                        self.end(Some(Self::new_line(Kind::Item, depth + 1, Some(marker))));
                        item.children.iter().for_each(|part| self.walk(part, look, depth + 1, pre));
                        self.end(Some(Self::new_line(Kind::Text, depth, None)));
                    }
                    other => self.walk(other, look, depth, pre),
                }
            }
            return self.end(Some(Self::new_line(Kind::Text, depth, None)));
        }
        let mut next = look.clone();
        if ["b", "strong", "th"].contains(&tag) {
            next.strong = true;
        }
        if tag == "code" {
            next.mono = true;
        }
        if ["i", "em"].contains(&tag) {
            next.italic = true;
        }
        if ["s", "strike", "del"].contains(&tag) {
            next.muted = true;
            next.strike = true;
        }
        if tag == "a" {
            next.href = href_of(&el.attrs);
            next.mention = mention_of(&el.attrs);
        }
        let heading = matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6");
        let block = BLOCK.contains(&tag) || tag == "li";
        if block {
            self.end(heading.then(|| Self::new_line(Kind::Heading, depth, None)));
        }
        if (tag == "td" || tag == "th") && !self.line.spans.is_empty() {
            self.push(&Look::default(), " · ".into());
        }
        el.children.iter().for_each(|child| self.walk(child, &next, depth, pre));
        if block {
            // A paragraph with nothing but a space in it, which is how an editor keeps an empty line.
            self.blank |= BLOCK.contains(&tag) && el.children.iter().all(|child| matches!(child, Node::Text(text) if text.trim().is_empty()) || matches!(child, Node::El(el) if el.tag == "br"));
            self.end(None);
        }
    }
}

/// Runs of whitespace as one space.
fn collapse(text: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if std::mem::take(&mut space) {
            out.push(' ');
        }
        out.push(c);
    }
    if space {
        out.push(' ');
    }
    out
}

/// The lines of `html`, each with the looks of its parts.
pub fn blocks_of(html: &str) -> Vec<Block> {
    let mut walker = Walker { blocks: Vec::new(), line: Walker::new_line(Kind::Text, 0, None), blank: false };
    for node in parse(html) {
        walker.walk(&node, &Look::default(), 0, false);
    }
    walker.end(None);
    walker.blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A comment or a tag between the `@` and the id put the join's start in the middle of it, where a letter of several
    /// bytes ended the page.
    #[test]
    fn an_id_after_something_between_it_and_the_at_joins_no_text() {
        let id = "<0f3a9c52-1b7e-4d68-9a21-5c4e8d7b6a10>";
        for html in [format!("llo@<!-- \u{17e}-->{id} hi"), format!("a@<b>{id}</b>"), format!("\u{17e}@{id}"), format!("@{id}"), format!("<{id}")] {
            blocks_of(&html);
        }
    }

    fn lines(html: &str) -> Vec<(Kind, usize, Option<String>, String)> {
        blocks_of(html).iter().map(|b| (b.kind, b.depth, b.marker.clone(), b.text())).collect()
    }

    /// A description is someone else's text. Lowercasing with `to_lowercase` moved the byte offsets ("İ" grows by a
    /// byte), and a link was cut at a fixed byte, so text like this stopped the page.
    #[test]
    fn attributes_with_letters_that_change_length_in_lowercase_or_end_mid_letter_are_read_without_a_panic() {
        assert_eq!(href_of("title=\"İİİİé\" href=\"https://dev.azure.com/acme\""), Some("https://dev.azure.com/acme".to_owned()));
        assert_eq!(href_of("href=\"aéééé\""), None);
        assert_eq!(href_of("href=\"http://dev.azure.com/acme\""), None);
        assert_eq!(alt_of("title=\"İİİé\" alt=\"Chart\""), Some("Chart".to_owned()));
    }

    #[test]
    fn paragraphs_nested_lists_and_code_become_lines_and_entities_are_decoded() {
        assert_eq!(
            lines("<p>Fails on <code>503</code> &amp; retries</p><ol><li>Start<ul><li>Stop the API</li></ul></li></ol><pre><code>a\n  b</code></pre>"),
            [
                (Kind::Text, 0, None, "Fails on 503 & retries".to_owned()),
                (Kind::Item, 1, Some("1.".into()), "Start".into()),
                (Kind::Item, 2, Some("•".into()), "Stop the API".into()),
                (Kind::Code, 0, None, "a\n  b".into()),
            ]
        );
    }

    #[test]
    fn scripts_and_styles_are_dropped_and_only_an_https_link_is_kept_as_one() {
        let blocks = blocks_of("<script>alert(1)</script><p><a href=\"https://dev.azure.com/acme/x\">here</a> <a href=\"http://example.com\">there</a></p>");
        let spans: Vec<(String, Option<String>)> = blocks.iter().flat_map(|b| b.spans.iter()).map(|s| (s.text.clone(), s.look.href.clone())).collect();
        assert_eq!(spans, [("here".to_owned(), Some("https://dev.azure.com/acme/x".to_owned())), (" ".into(), None), ("there".into(), None)]);
    }

    #[test]
    fn looks_headings_breaks_images_tables_and_odd_markup() {
        let blocks = blocks_of("<h2>Plan</h2>Line one<br>Line two <b>bold</b> <s>old</s><img src=x alt=\"a\" alt=\"b\"><table><tr><td>a</td><td>b</td></tr></table>&#65;&#x42;&bogus; 1 < 2 <!-- gone --> <unclosed");
        assert_eq!(blocks[0].kind, Kind::Heading);
        assert_eq!(blocks[0].text(), "Plan");
        assert_eq!(blocks[1].text(), "Line one");
        assert!(blocks[2].spans.iter().any(|s| s.look.strong && s.text == "bold"));
        assert!(blocks[2].spans.iter().any(|s| s.look.muted && s.text == "old"));
        assert!(blocks.iter().any(|b| b.text().contains("a · b")));
        assert!(blocks.iter().any(|b| b.text().contains("AB&bogus; 1 < 2")), "{:?}", blocks.iter().map(Block::text).collect::<Vec<_>>());
    }

    #[test]
    fn a_close_tag_with_no_open_one_is_ignored_and_one_closes_what_was_opened_inside_it() {
        assert_eq!(lines("</b><div>a<span>b</div>c")[0].3, "ab");
        assert_eq!(lines("</b><div>a<span>b</div>c")[1].3, "c");
    }

    const ID: &str = "0f3a9c52-1b7e-4d68-9a21-5c4e8d7b6a10";

    fn flags(html: &str) -> Vec<(String, bool, bool)> {
        blocks_of(html).iter().map(|b| (b.text(), b.blank_before, b.is_bold())).collect()
    }

    /// The editor writes `<div><br></div>` or `<p>&nbsp;</p>` for a line the author left empty, and the lines dropped it, so
    /// nothing told one group from the next.
    #[test]
    fn an_empty_line_the_author_left_marks_the_next_block_and_formatting_whitespace_does_not() {
        assert_eq!(
            flags("<div>a</div><div><br></div><div>b</div><p>&nbsp;</p><p>c</p><div>\n <p>d</p>\n</div><p>e<br><br>f</p>"),
            [("a".to_owned(), false, false), ("b".into(), true, false), ("c".into(), true, false), ("d".into(), false, false), ("e".into(), false, false), ("f".into(), true, false)]
        );
        assert_eq!(flags("<div><br></div><p>a</p>")[0].1, false, "none above the first");
    }

    #[test]
    fn a_line_is_bold_when_all_its_words_are() {
        assert_eq!(flags("<p><b>AC1:</b> Retry</p><p><strong>Given a user</strong> </p><p>plain</p>").iter().map(|f| f.2).collect::<Vec<_>>(), [false, true, false]);
    }

    #[test]
    fn a_bare_https_address_is_a_link_without_the_dot_that_ends_the_sentence() {
        let spans: Vec<(String, Option<String>)> = blocks_of("<p>See https://example.com/a?b=1&amp;c=2. Not http://example.com, nor <code>https://in.code/x</code>.</p>")[0].spans.iter().map(|s| (s.text.clone(), s.look.href.clone())).collect();
        assert_eq!(spans[0], ("See ".to_owned(), None));
        assert_eq!(spans[1], ("https://example.com/a?b=1&c=2".to_owned(), Some("https://example.com/a?b=1&c=2".to_owned())));
        assert!(spans[2..].iter().all(|(_, href)| href.is_none()), "{spans:?}");
    }

    #[test]
    fn a_mention_keeps_the_id_whichever_way_azure_devops_wrote_it() {
        let ids = |html: &str| mentions(&blocks_of(html));
        let someone = Some(ID.to_owned());
        // The HTML form carries the name.
        assert_eq!(ids(&format!("<p><a href=\"#\" data-vss-mention=\"version:2.0,{ID}\">@Ada Lovelace</a> look</p>")), [(ID.into(), Some("Ada Lovelace".into()))]);
        // A Markdown comment holds the id, in brackets as a tag, as text or as the escaped text of one.
        for html in [format!("<p>@<{ID}> look</p>"), format!("<p>@{ID} look</p>"), format!("<p>@&lt;{}&gt; look</p>", ID.to_uppercase()), format!("<div>@<{ID}></div>")] {
            assert_eq!(ids(&html), [(ID.into(), None)], "{html}");
            assert_eq!(blocks_of(&html)[0].spans.iter().find(|s| s.look.mention == someone).map(|s| s.text.clone()), Some(format!("@{ID}")), "{html}");
        }
        assert!(ids("<p>mail me@example.com and @<not-an-id></p>").is_empty());
    }
}

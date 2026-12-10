//! Review comments: the notes you leave on lines in Wings' diff viewer, from the side panel's Review changes. The Changes
//! plugin sends each as the `review-comment` event, which this plugin's main passes on to the chat page (by the key the
//! page put in its `open-changes` event). The chat keeps them above the message box until you send your next message,
//! which carries them, each as `path:line`, the line quoted, and what you said.

use serde_json::{Value, json};
use std::cell::RefCell;

/// The event of the Changes plugin that carries a comment (`events` in the manifest), and what the main tells the chat
/// pages: the event's data.
pub const EVENT: &str = "review-comment";

/// What the main tells the chat pages when a comment is typed in a viewer a chat opened itself (`chat::review_changes`):
/// the viewer's own data, with its `diffId`.
pub const VIEWER_EVENT: &str = "viewer-comment";

/// The most bytes of comments a chat keeps before the next message, as saved in the tab's state. Wings keeps 64,000
/// characters of a tab's state, in which the session, the folders and the rest take some, so the comments get this much:
/// a count (there were 50) said nothing of what fits, a long comment with its quoted lines taking what ten short ones do.
pub const KEEP_BYTES: usize = 40_000;

/// What `apply` did with an event.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Applied {
    /// Not a comment, or one taken back that wasn't there: nothing changed.
    Nothing,
    /// A comment kept or replaced, or one taken back.
    Changed,
    /// A comment that can't be kept, for there is no room left for it in the tab's state.
    Full,
}

impl Applied {
    pub fn changed(self) -> bool {
        self == Self::Changed
    }
}

/// What the page says when a comment can't be kept.
pub const FULL: &str = "That comment wasn't kept: the comments here fill what a tab can save. Send them with a message first, or remove some.";

thread_local! {
    static KEY: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// What names this chat page in the events it asks the Changes plugin for, so a comment finds its chat among the open
/// ones: made the first time it is needed.
pub fn key() -> String {
    KEY.with(|key| {
        key.borrow_mut()
            .get_or_insert_with(|| format!("chat-{:x}", (wings_plugin::host::now() * 1000.0) as u64))
            .clone()
    })
}

/// One comment on a line, as the viewer's author wrote it.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    /// The viewer's draft id with when that viewer opened: it names the comment for taking it back.
    pub id: String,
    pub path: String,
    /// On the line as it was before the change, else as it is after.
    pub old: bool,
    pub line: u64,
    /// The last line, for a comment on a range.
    pub end_line: Option<u64>,
    /// The text of the line, or of the lines.
    pub quote: String,
    pub body: String,
}

impl Comment {
    /// `path:line`, or `path:line-end` for a range, and where it counts from when that's the old side.
    pub fn place(&self) -> String {
        let range = self.end_line.map_or(String::new(), |end| format!("-{end}"));
        format!("{}:{}{range}{}", self.path, self.line, if self.old { " (old side)" } else { "" })
    }

    /// A chip's label: the file's name and the line.
    pub fn chip(&self) -> String {
        format!("{}:{}", self.path.rsplit('/').next().unwrap_or(&self.path), self.line)
    }

    fn json(&self) -> Value {
        let mut saved = json!({ "id": self.id, "path": self.path, "old": self.old, "line": self.line, "quote": self.quote, "body": self.body });
        if let Some(end) = self.end_line {
            saved["endLine"] = end.into();
        }
        saved
    }

    fn of(saved: &Value) -> Option<Self> {
        Some(Self {
            id: saved["id"].as_str()?.to_owned(),
            path: saved["path"].as_str().filter(|path| !path.is_empty())?.to_owned(),
            old: saved["old"].as_bool().unwrap_or(false) || saved["side"] == "old",
            line: saved["line"].as_u64().filter(|line| *line > 0)?,
            end_line: saved["endLine"].as_u64(),
            quote: saved["quote"].as_str().unwrap_or_default().to_owned(),
            body: saved["body"].as_str().filter(|body| !body.trim().is_empty())?.to_owned(),
        })
    }
}

/// What the tab keeps of the comments not sent yet.
pub fn to_json(comments: &[Comment]) -> Value {
    Value::Array(comments.iter().map(Comment::json).collect())
}

/// The comments a tab kept.
pub fn from_json(saved: &Value) -> Vec<Comment> {
    let mut kept = Vec::new();
    for comment in saved.as_array().into_iter().flatten().filter_map(Comment::of) {
        if fits(&kept, &comment) {
            kept.push(comment);
        }
    }
    kept
}

/// The bytes a comment takes in the tab's state.
fn size(comment: &Comment) -> usize {
    comment.json().to_string().len()
}

/// Whether `comment` fits after `kept` within `KEEP_BYTES`.
pub fn fits(kept: &[Comment], comment: &Comment) -> bool {
    kept.iter().map(size).sum::<usize>() + size(comment) <= KEEP_BYTES
}

/// A comment, or a comment taken back, that the Changes plugin sent for this chat (`data`), applied to `comments`. Whether
/// they changed, or that there was no room for one. A comment with an id already there replaces it.
pub fn apply(comments: &mut Vec<Comment>, data: &Value) -> Applied {
    let Some(id) = data["id"].as_str() else {
        return Applied::Nothing;
    };
    if data["delete"] == true {
        let before = comments.len();
        comments.retain(|comment| comment.id != id);
        return if comments.len() != before { Applied::Changed } else { Applied::Nothing };
    }
    let Some(comment) = Comment::of(data) else {
        return Applied::Nothing;
    };
    let at = comments.iter().position(|had| had.id == id);
    let others: Vec<Comment> = comments.iter().filter(|had| had.id != id).cloned().collect();
    if !fits(&others, &comment) {
        return Applied::Full;
    }
    match at {
        Some(at) => comments[at] = comment,
        None => comments.push(comment),
    }
    Applied::Changed
}

/// "2 comments on 2 files", "1 comment on the plan", or both.
pub fn summary(comments: &[Comment]) -> String {
    let mut files: Vec<&str> = comments.iter().filter(|comment| !crate::plan_doc::is_plan(&comment.path)).map(|comment| comment.path.as_str()).collect();
    files.sort_unstable();
    files.dedup();
    let mut plans: Vec<&str> = comments.iter().filter(|comment| crate::plan_doc::is_plan(&comment.path)).map(|comment| comment.path.as_str()).collect();
    plans.sort_unstable();
    plans.dedup();
    let many = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut on = Vec::new();
    if !files.is_empty() {
        on.push(many(files.len(), "file"));
    }
    match plans.len() {
        0 => {}
        1 => on.push("the plan".to_owned()),
        n => on.push(many(n, "plan")),
    }
    format!("{} on {}", many(comments.len(), "comment"), on.join(" and "))
}

/// A fence of backticks that the quoted text can't end early.
fn fence(quote: &str) -> String {
    let (mut run, mut longest) = (0, 0);
    for c in quote.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "`".repeat((longest + 1).max(3))
}

/// One comment as the message gives it: its `path:line`, the quoted lines in a fenced block, then what was said.
fn note(comment: &Comment) -> String {
    let quote = comment.quote.trim_end_matches('\n');
    let quoted = if quote.is_empty() {
        String::new()
    } else {
        let fence = fence(quote);
        format!("{fence}\n{quote}\n{fence}\n")
    };
    format!("{}\n{quoted}{}", comment.place(), comment.body.trim())
}

/// `text` with the comments after it, those on the changes and then those on a plan, each under its own heading. Without
/// comments, `text` as it was.
pub fn message(text: &str, comments: &[Comment]) -> String {
    if comments.is_empty() {
        return text.to_owned();
    }
    let (plans, changes): (Vec<&Comment>, Vec<&Comment>) = comments.iter().partition(|comment| crate::plan_doc::is_plan(&comment.path));
    let group = |heading: &str, of: Vec<&Comment>| (!of.is_empty()).then(|| format!("{heading}\n\n{}", of.into_iter().map(note).collect::<Vec<_>>().join("\n\n")));
    let groups: Vec<String> = [group("Review comments on the changes:", changes), group("Comments on the plan (lines count from the plan's first):", plans)].into_iter().flatten().collect();
    let head = if text.trim().is_empty() { String::new() } else { format!("{}\n\n", text.trim()) };
    format!("{head}{}", groups.join("\n\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn comment(id: &str, path: &str, line: u64, body: &str) -> Comment {
        Comment { id: id.into(), path: path.into(), old: false, line, end_line: None, quote: "let a = 1;".into(), body: body.into() }
    }

    #[test]
    fn comments_go_after_the_message_each_with_its_place_the_quoted_line_and_what_was_said() {
        let list = [
            comment("1:-1", "src/a.rs", 12, "Why one?"),
            Comment { old: true, end_line: Some(5), quote: "one\ntwo".into(), ..comment("1:-2", "src/b.rs", 3, "Keep it.") },
        ];
        assert_eq!(
            message("Fix these", &list),
            "Fix these\n\nReview comments on the changes:\n\nsrc/a.rs:12\n```\nlet a = 1;\n```\nWhy one?\n\nsrc/b.rs:3-5 (old side)\n```\none\ntwo\n```\nKeep it."
        );
        // Sent alone, the comments are the message.
        assert!(message("  ", &list).starts_with("Review comments on the changes:\n\nsrc/a.rs:12"));
        // A quote with a fence in it gets a longer one; no quote, no block.
        let fenced = Comment { quote: "a ```b``` c".into(), ..comment("1:-3", "a", 1, "x") };
        assert!(message("", &[fenced]).contains("````\na ```b``` c\n````\n"));
        let bare = Comment { quote: String::new(), ..comment("1:-4", "a", 1, "x") };
        assert!(message("", &[bare]).ends_with("a:1\nx"));
    }

    #[test]
    fn nothing_is_added_when_there_are_no_comments() {
        assert_eq!(message("Just this", &[]), "Just this");
        assert_eq!(message("", &[]), "");
    }

    #[test]
    fn a_comment_event_adds_one_a_repeat_replaces_it_and_a_delete_removes_it() {
        let mut list = Vec::new();
        let event = |id: &str, body: &str| json!({ "chat": "c", "path": "src/a.rs", "side": "old", "line": 4, "quote": "q", "body": body, "id": id });
        assert!(apply(&mut list, &event("7:-1", "First")).changed());
        assert!(apply(&mut list, &event("7:-2", "Second")).changed());
        assert!(apply(&mut list, &event("7:-1", "First, again")).changed());
        assert_eq!(list.iter().map(|c| c.body.as_str()).collect::<Vec<_>>(), ["First, again", "Second"]);
        assert!(list[0].old);
        // The same draft number from another viewer is another comment.
        assert!(apply(&mut list, &event("9:-1", "Elsewhere")).changed());
        assert_eq!(list.len(), 3);
        assert!(apply(&mut list, &json!({ "chat": "c", "delete": true, "id": "7:-2" })).changed());
        assert!(!apply(&mut list, &json!({ "chat": "c", "delete": true, "id": "7:-2" })).changed());
        assert_eq!(list.len(), 2);
        // What isn't a comment changes nothing.
        assert!(!apply(&mut list, &json!({ "path": "a", "line": 1, "body": "no id" })).changed());
        assert!(!apply(&mut list, &json!({ "id": "1:1", "path": "a", "line": 0, "body": "no line" })).changed());
        assert!(!apply(&mut list, &json!({ "id": "1:2", "path": "a", "line": 1, "body": "  " })).changed());
        assert_eq!(list.len(), 2);
    }

    #[test]
    fn comments_are_bounded_by_the_bytes_they_take_and_one_that_does_not_fit_is_refused() {
        let event = |id: &str, body: &str| json!({ "chat": "c", "path": "src/a.rs", "line": 4, "quote": "q", "body": body, "id": id });
        let mut list = Vec::new();
        // More than fifty short comments are all kept.
        for n in 0..80 {
            assert_eq!(apply(&mut list, &event(&format!("1:{n}"), "short")), Applied::Changed);
        }
        assert_eq!(list.len(), 80);
        // A few long ones fill the room, and the next is refused, not dropped without a word.
        let long = "x".repeat(12_000);
        let mut list = Vec::new();
        let results: Vec<Applied> = (0..5).map(|n| apply(&mut list, &event(&format!("2:{n}"), &long))).collect();
        assert_eq!(results, [Applied::Changed, Applied::Changed, Applied::Changed, Applied::Full, Applied::Full]);
        assert!(to_json(&list).to_string().len() <= KEEP_BYTES);
        // A comment replaced by a longer one is judged without its old self.
        assert_eq!(apply(&mut list, &event("2:0", "short again")), Applied::Changed);
        // What the tab saved comes back whole.
        assert_eq!(from_json(&to_json(&list)), list);
    }

    #[test]
    fn the_summary_counts_comments_and_the_files_they_are_on_and_a_tab_keeps_them() {
        let list = [comment("1:1", "a.rs", 1, "x"), comment("1:2", "a.rs", 9, "y"), comment("1:3", "b.rs", 2, "z")];
        assert_eq!(summary(&list), "3 comments on 2 files");
        assert_eq!(summary(&list[..1]), "1 comment on 1 file");
        assert_eq!(list[0].chip(), "a.rs:1");
        assert_eq!(comment("1:1", "src/deep/a.rs", 8, "x").chip(), "a.rs:8");
        let kept = from_json(&to_json(&list));
        assert_eq!(kept, list);
        assert!(from_json(&Value::Null).is_empty());
        assert_eq!(from_json(&json!([{ "id": "1:1" }, 3])).len(), 0);
    }

    #[test]
    fn comments_on_a_plan_go_under_their_own_heading_after_those_on_the_changes() {
        let plan = Comment { quote: "2. Add tests".into(), ..comment("plan-1-5-9", "plan #1", 5, "Which tests?") };
        let list = [plan.clone(), comment("1:-1", "src/a.rs", 12, "Why one?")];
        assert_eq!(
            message("Go on", &list),
            "Go on\n\nReview comments on the changes:\n\nsrc/a.rs:12\n```\nlet a = 1;\n```\nWhy one?\n\nComments on the plan (lines count from the plan's first):\n\nplan #1:5\n```\n2. Add tests\n```\nWhich tests?"
        );
        assert!(message("", &[plan.clone()]).starts_with("Comments on the plan"));
        assert_eq!(summary(&[plan.clone()]), "1 comment on the plan");
        assert_eq!(summary(&list), "2 comments on 1 file and the plan");
        let second = Comment { path: "plan #2".into(), ..plan.clone() };
        assert_eq!(summary(&[plan, second]), "2 comments on 2 plans");
    }
}

/// Review of what Claude changed in this session, which the chat opens in the diff viewer itself.
#[cfg(all(test, feature = "chat"))]
mod session_review_tests {
    use std::{cell::RefCell, rc::Rc};

    use serde_json::{Value, json};
    use wings_plugin::{host, task};

    use crate::chat;

    fn wings() -> Rc<RefCell<Vec<(String, Value)>>> {
        wings_plugin::git::forget_repo_roots();
        let calls = Rc::new(RefCell::new(Vec::new()));
        let kept = calls.clone();
        host::testing::answer(move |method, params| {
            kept.borrow_mut().push((method.to_owned(), params.clone()));
            Ok(json!({ "id": "chat:1" }))
        });
        calls
    }

    /// Where the folder is in no git repo, a file changed outside it, or one git ignores, is counted apart from the folder's.
    #[test]
    fn outside_a_repo_the_count_is_the_folders_edits_and_the_rest_are_elsewhere() {
        let _calls = wings();
        let edit = |path: &str, added: usize| json!({ "tool_use_result": { "filePath": path, "structuredPatch": [{ "oldStart": 1, "oldLines": 0, "newStart": 1, "newLines": added, "lines": (0..added).map(|n| format!("+l{n}")).collect::<Vec<_>>() }] } });
        chat::with(|c| {
            c.session = crate::session::Session::default();
            c.cwd = "/shop".into();
            c.files = crate::mentions::Files::from_git("src/cart.rs\0README.md\0");
            c.session.edits.heard(&edit("/shop/src/cart.rs", 3), 1);
            c.session.edits.heard(&edit("/shop/notes/ignored.md", 5), 2);
            c.session.edits.heard(&edit("/home/me/.claude/rules/x.md", 7), 3);
        });
        let here = chat::with(|c| chat::changes(c)).expect("changed");
        assert_eq!((here.files, here.added, here.elsewhere), (1, 3, 2));
        let drawn = chat::with(|c| crate::view::side_sections(c, false).into_iter().map(|node| wings_plugin::ui::tree_json(node).to_string()).collect::<String>());
        assert!(drawn.contains("Changes · 1 file") && drawn.contains("+2 elsewhere"), "{drawn}");
    }

    #[test]
    fn outside_a_repo_the_counts_and_the_viewer_cover_what_claude_changed_in_this_session() {
        let calls = wings();
        chat::with(|c| {
            c.session = crate::session::Session::default();
            c.cwd = "/shop".into();
            assert!(chat::changes(c).is_none(), "nothing changed, so no count");
            c.session.edits.heard_counts(5, 2);
        });
        // A later turn's edit adds to the same file's count.
        chat::with(|c| c.session.edits.heard_counts(1, 0));
        let total = chat::with(|c| chat::changes(c)).expect("changed");
        assert_eq!((total.files, total.added, total.removed), (1, 6, 2));
        chat::review_changes();
        task::block_on(async {});
        let opened = calls.borrow().iter().find(|(method, _)| method == "openDiff").cloned().expect("opened the viewer").1;
        assert_eq!(opened["allowNewComments"], true);
        let patch = calls.borrow().iter().find(|(method, _)| method == "updateDiff").cloned().expect("filled the viewer").1["patch"].as_str().unwrap().to_owned();
        assert!(patch.contains("f.rs") && patch.contains("+new 4") && patch.contains("-old 1"), "{patch}");
        assert!(chat::with(|c| c.reviewing == ["chat:1"]));
    }

    /// The chat edited one file; git shows three changed in the repo, one of them new. The button counts git's three with git's
    /// lines, and the viewer opens all three, the new file as all added.
    #[test]
    fn in_a_repo_the_button_and_the_viewer_cover_every_uncommitted_file_not_only_the_chats_edits() {
        let calls = crate::uncommitted::tests::fake_repo();
        chat::with(|c| {
            c.session = crate::session::Session::default();
            c.uncommitted = None;
            c.cwd = "/shop".into();
            c.session.edits.heard_counts(1, 0);
        });
        assert_eq!(chat::with(|c| chat::changes(c).map(|total| total.files)), Some(1), "until git answers, the chat's own edit");
        let run = chat::with(|c| c.run);
        chat::load_git(run, "/shop".into());
        task::block_on(async {});
        let total = chat::with(|c| chat::changes(c)).expect("changed");
        assert_eq!((total.files, total.added, total.removed, total.elsewhere), (3, 5, 5, 0));
        let drawn = chat::with(|c| crate::view::side_sections(c, false).into_iter().map(|node| wings_plugin::ui::tree_json(node).to_string()).collect::<String>());
        assert!(drawn.contains("Changes · 3 files"), "{drawn}");
        chat::review_changes();
        task::block_on(async {});
        let patch = calls.borrow().iter().find(|(method, _)| method == "updateDiff").cloned().expect("filled the viewer").1["patch"].as_str().unwrap().to_owned();
        assert!(patch.contains("a/src/cart.ts") && patch.contains("a/src/old.ts") && patch.contains("+++ b/src/new.ts\n@@ -0,0 +1,3 @@\n+one"), "{patch}");
        let opened = calls.borrow().iter().find(|(method, _)| method == "openDiff").cloned().expect("opened the viewer").1;
        assert_eq!((opened["title"].as_str(), opened["cwd"].as_str()), (Some("Uncommitted changes"), Some("/shop")));
    }

    #[test]
    fn a_comment_in_a_viewer_this_chat_opened_is_kept_and_one_in_another_viewer_is_not() {
        chat::with(|c| (c.review.clear(), c.reviewing = vec!["chat:1".into()]));
        let comment = |viewer: &str| json!({ "diffId": viewer, "path": "f.rs", "side": "new", "line": 3, "quote": "let a = 1;", "body": "Why?", "id": -1 });
        chat::viewer_comment(&comment("other:9"));
        assert!(chat::with(|c| c.review.is_empty()));
        chat::viewer_comment(&comment("chat:1"));
        assert_eq!(chat::with(|c| c.review.iter().map(|comment| comment.place()).collect::<Vec<_>>()), ["f.rs:3"]);
        chat::viewer_comment(&json!({ "diffId": "chat:1", "delete": true, "id": -1 }));
        assert!(chat::with(|c| c.review.is_empty()));
    }
}

//! What Claude shares with the `SendUserFile` tool: `{ files: [path], caption?, display?, status }`, answered with "N files
//! delivered to user" and each file's id. It shows as its own block in the reply (`shared_files_view.rs`), not in the
//! run of tool calls: the caption, then each picture inline and any other file as a card that opens it.

use serde_json::Value;

/// The tool call that shares files with you.
pub const TOOL: &str = "SendUserFile";
/// The most files of one call that show.
const MOST: usize = 24;

#[derive(Debug, Default, PartialEq)]
#[cfg_attr(test, derive(Clone))]
pub struct Shared {
    pub caption: String,
    pub files: Vec<String>,
}

impl Shared {
    pub fn parse(input: &Value) -> Self {
        let files = input["files"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|path| !path.is_empty()).take(MOST).map(str::to_owned).collect();
        Shared { caption: input["caption"].as_str().unwrap_or_default().trim().to_owned(), files }
    }
}

/// Whether Wings can show the file as a picture, by its name: png, jpeg, gif or webp.
pub fn is_picture(path: &str) -> bool {
    path.rsplit_once('.').is_some_and(|(_, ext)| ["png", "jpg", "jpeg", "gif", "webp"].iter().any(|kind| ext.eq_ignore_ascii_case(kind)))
}

/// A file's name, and the folder it is in.
pub fn split(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((folder, name)) if !name.is_empty() => (name, if folder.is_empty() { "/" } else { folder }),
        _ => (path, ""),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_input_gives_the_caption_and_the_files() {
        let shared = Shared::parse(&json!({ "files": ["/tmp/a.png", 3, "", "/tmp/b.md"], "caption": " Two things ", "display": "render", "status": "proactive" }));
        assert_eq!(shared, Shared { caption: "Two things".into(), files: vec!["/tmp/a.png".into(), "/tmp/b.md".into()] });
        assert_eq!(Shared::parse(&json!({})), Shared::default());
    }

    #[test]
    fn pictures_are_told_by_their_extension_and_a_path_splits_into_name_and_folder() {
        assert!(is_picture("/tmp/a.PNG") && is_picture("/x/y.jpeg") && is_picture("b.webp"));
        assert!(!is_picture("/tmp/a.md") && !is_picture("/tmp/png"));
        assert_eq!(split("/tmp/shots/a.png"), ("a.png", "/tmp/shots"));
        assert_eq!(split("/a.png"), ("a.png", "/"));
        assert_eq!(split("a.png"), ("a.png", ""));
    }
}

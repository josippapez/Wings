//! Pictures in the conversation: the ones you attach, the ones a tool gives back (Read of an image, a screenshot, an MCP
//! tool) and any in Claude's own content. Their bytes go to Wings once, under an id, and the conversation keeps only that
//! id (`host::register_image`, shown by `ui::image`), so a screenshot-heavy session holds no megabytes here and the page
//! never sends them again. A transcript's pictures are kept by Wings itself, which says their ids.

use std::{cell::RefCell, collections::HashMap};

use wings_plugin::{host, task};

pub use claude_code_parse::images::{flush, id, is_shown, keep, of_block};
#[cfg(test)]
pub use claude_code_parse::images::{PER_RESULT, pending, reset};
use claude_code_parse::images::fnv;

/// Whether Wings has read a file's picture, is still reading it, or couldn't (a Wings before 0.2.161, a file that is gone,
/// one too big or not a picture): the file then shows as a card with no preview.
#[derive(Clone, Copy, Debug, PartialEq)]
enum File {
    Reading,
    Ready,
    Failed,
}

thread_local! {
    /// The picture files Wings was asked to read, by path.
    static FILES: RefCell<HashMap<String, File>> = RefCell::new(HashMap::new());
}

/// Asks Wings to read the picture file `path` (`host::register_image_file`), once, and redraws when it has. The id the page
/// shows it by is `file_id`.
pub fn keep_file(path: &str) {
    if FILES.with(|files| files.borrow().contains_key(path)) {
        return;
    }
    FILES.with(|files| files.borrow_mut().insert(path.to_owned(), File::Reading));
    let (path, call) = (path.to_owned(), host::register_image_file(&file_id(path), path));
    task::spawn(async move {
        let state = if call.await.is_ok() { File::Ready } else { File::Failed };
        FILES.with(|files| files.borrow_mut().insert(path, state));
        #[cfg(feature = "chat")]
        crate::chat::with(|_| ());
    });
}

/// The id of the picture of the file `path`.
fn file_id(path: &str) -> String {
    format!("f{:016x}", fnv(path.as_bytes()))
}

/// The id to show the file `path` by, once Wings has read it as a picture.
pub fn file_picture(path: &str) -> Option<String> {
    FILES.with(|files| files.borrow().get(path).copied()).filter(|state| *state == File::Ready).map(|_| file_id(path))
}

/// Has the picture file `path` read, as Wings answering would.
#[cfg(test)]
pub fn mark_file(path: &str, ready: bool) {
    FILES.with(|files| files.borrow_mut().insert(path.to_owned(), if ready { File::Ready } else { File::Failed }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture's id names that picture, whatever was kept before it, so the first picture of two chat tabs (each its
    /// own count before) never share an id in the plugin's one store.
    #[test]
    fn a_pictures_id_comes_from_the_picture_not_from_how_many_came_before() {
        reset();
        let first = keep("aGVsbG8=");
        let other = keep("d29ybGQ=");
        assert_ne!(first, other);
        assert_eq!(keep("aGVsbG8="), first, "the same picture kept again, after another, has the same id");
        reset();
    }
}

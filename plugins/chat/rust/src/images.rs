//! Pictures in the conversation: the ones you attach, the ones a tool gives back (Read of an image, a screenshot, an MCP
//! tool) and any in Claude's own content. Their bytes go to Wings once, under an id, and the conversation keeps only that
//! id (`host::register_image`, shown by `ui::image`), so a screenshot-heavy session holds no megabytes here and the page
//! never sends them again. A transcript's pictures are kept by Wings itself, which says their ids.

use std::{cell::RefCell, collections::HashMap};

use serde_json::Value;
use wings_plugin::{host, task};

/// The most pictures one tool result shows.
pub const PER_RESULT: usize = 6;
/// The id of a picture that can't show: one Wings wouldn't keep, or too big to send.
const GONE: &str = "gone";
/// The longest base64 text of a picture Wings keeps (5 MB of bytes).
const MOST: usize = 5 * 1024 * 1024 / 3 * 4 + 4;

thread_local! {
    /// The pictures heard and not yet sent to Wings, by id.
    static PENDING: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// The id to show the picture `data` (base64) by. It goes to Wings at the next `flush`. Every chat tab registers into the
/// plugin's one store, so the id comes from the picture, as Wings names a transcript's: ids counted from 1 in each tab
/// had a chat's first picture replace the first picture of every other chat.
pub fn keep(data: &str) -> String {
    let id = id(data);
    if id != GONE {
        PENDING.with(|pending| pending.borrow_mut().push((id.clone(), data.to_owned())));
    }
    id
}

/// The id `keep` gives the picture `data`, without keeping it.
fn id(data: &str) -> String {
    if data.len() > MOST {
        return GONE.to_owned();
    }
    format!("p{:016x}", fnv(data.as_bytes()))
}

/// The id `of_block` gives the picture in an `image` content block, without keeping it: for what reads a block the session
/// has already kept (`session/frames.rs`).
pub fn id_of_block(block: &Value) -> Option<String> {
    let source = &block["source"];
    match source["type"].as_str()? {
        "base64" => Some(source["data"].as_str().map_or_else(|| GONE.to_owned(), id)),
        "registered" => source["id"].as_str().map(str::to_owned),
        _ => Some(GONE.to_owned()),
    }
}

/// The id of the picture in an `image` content block: its base64 is kept for Wings, and one a transcript read already
/// registered (`source.type` `registered`) names its id. A picture Wings wouldn't keep is `GONE`.
pub fn of_block(block: &Value) -> Option<String> {
    let source = &block["source"];
    match source["type"].as_str()? {
        "base64" => Some(source["data"].as_str().map_or_else(|| GONE.to_owned(), keep)),
        "registered" => source["id"].as_str().map(str::to_owned),
        _ => Some(GONE.to_owned()),
    }
}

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

/// Sends Wings the pictures heard since the last call.
pub fn flush() {
    for (id, data) in PENDING.with(|pending| std::mem::take(&mut *pending.borrow_mut())) {
        host::register_image(&id, &data);
    }
}

/// Whether the picture can show: every one does, however many came before it (Wings keeps the pictures it is given
/// within its own budget and says so by itself, and a long column lays out only what is in view). Only one Wings
/// wouldn't keep, or too big to send, is a note.
pub fn is_shown(id: &str) -> bool {
    id != GONE
}

/// FNV-1a, 64 bits: enough to tell pictures apart, with no hashing crate in the module.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

/// What a test starts from: nothing heard yet.
#[cfg(test)]
pub fn reset() {
    PENDING.with(|pending| pending.borrow_mut().clear());
}

/// Has the picture file `path` read, as Wings answering would.
#[cfg(test)]
pub fn mark_file(path: &str, ready: bool) {
    FILES.with(|files| files.borrow_mut().insert(path.to_owned(), if ready { File::Ready } else { File::Failed }));
}

/// The pictures heard and not yet sent to Wings.
#[cfg(test)]
pub fn pending() -> Vec<(String, String)> {
    PENDING.with(|pending| pending.borrow().clone())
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

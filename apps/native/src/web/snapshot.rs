//! A web view's snapshots: saved as PNGs in its plugin's web folder, no more than `LONGEST` pixels on their long side, so
//! one goes to Claude as an image it reads whole (`LONGEST_PAGE` for a whole page's). A plugin's tool hands one on by its
//! path (`attach`), which has to be one of these files: a plugin can't have Wings read any other.

use std::path::{Path, PathBuf};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};

/// The most pixels on a snapshot's long side.
pub const LONGEST: u32 = 1600;
/// The most on a whole page's, whose text `LONGEST` would leave unreadable.
pub const LONGEST_PAGE: u32 = 8000;
/// The snapshots, and the PDFs, kept in a folder: the oldest go past this.
pub const KEPT: usize = 20;

/// Saves `png` in `dir`, scaled down to `longest` pixels on its long side if it is bigger: `{ path, width, height }`.
pub fn save(dir: &Path, png: &[u8], longest: u32) -> Result<Value, String> {
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).map_err(|error| error.to_string())?;
    let (width, height) = (image.width(), image.height());
    let image = if width.max(height) > longest {
        image.resize(longest, longest, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let path = dir.join(name("png"));
    image.save_with_format(&path, image::ImageFormat::Png).map_err(|error| error.to_string())?;
    prune(dir, "png", KEPT);
    Ok(json!({ "path": path, "width": image.width(), "height": image.height() }))
}

/// The name of a new file of `extension` Wings saves in a snapshots folder, by the time it is saved.
pub fn name(extension: &str) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
    // Two in the same millisecond (two pages at once) each keep their own.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let next = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{now}x{next}.{extension}")
}

/// Keeps the newest `kept` files of `extension` Wings named (`name`) in `dir`, and every file an agent named there (a
/// `snapshot`'s `path`): twenty of those, whose names sort after the times, had the snapshot just saved removed.
pub fn prune(dir: &Path, extension: &str, kept: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let ours = |path: &Path| path.extension().is_some_and(|ext| ext == extension) && path.file_stem().is_some_and(|stem| stem.to_string_lossy().bytes().all(|byte| byte.is_ascii_digit() || byte == b'x'));
    let mut shots: Vec<PathBuf> = entries.filter_map(|entry| Some(entry.ok()?.path())).filter(|path| ours(path)).collect();
    // Named by the time they were taken, so their names sort oldest first.
    shots.sort();
    let extra = shots.len().saturating_sub(kept);
    for old in &shots[..extra] {
        let _ = std::fs::remove_file(old);
    }
}

/// The image content of the snapshot at `path` for a tool's answer, when it is one of the plugin's (`web_dir`'s).
pub fn attach(web_dir: &Path, path: &str) -> Result<Value, String> {
    let shots = web_dir.join("screenshots");
    let path = Path::new(path);
    let inside = path.parent().is_some_and(|parent| parent == shots)
        && path.extension().is_some_and(|ext| ext == "png")
        && path.file_name().is_some_and(|name| name.to_string_lossy().bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'.'));
    if !inside {
        return Err("A tool's image is one of its plugin's web snapshots".into());
    }
    let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
    Ok(json!({ "type": "image", "mimeType": "image/png", "data": STANDARD.encode(bytes) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::new(width, height).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    }

    #[test]
    fn a_snapshot_is_saved_no_bigger_than_claude_reads_and_only_those_attach() {
        let dir = tempfile::tempdir().unwrap();
        let web = dir.path().join("plugin-web/browser.s");
        let shots = web.join("screenshots");
        let saved = save(&shots, &png(3200, 1000), LONGEST).unwrap();
        assert_eq!((saved["width"].as_u64(), saved["height"].as_u64()), (Some(1600), Some(500)), "the long side at 1600");
        let small = save(&shots, &png(390, 844), LONGEST).unwrap();
        assert_ne!(small["path"], saved["path"], "each its own file");
        assert_eq!((small["width"].as_u64(), small["height"].as_u64()), (Some(390), Some(844)), "never scaled up");
        let path = saved["path"].as_str().unwrap();
        assert_eq!(attach(&web, path).unwrap()["mimeType"], "image/png");
        // Any other file, even one beside them, isn't read.
        std::fs::write(web.join("secret.png"), b"x").unwrap();
        assert!(attach(&web, &web.join("secret.png").to_string_lossy()).is_err());
        assert!(attach(&web, &format!("{}/../secret.png", shots.display())).is_err());
        assert!(attach(&web, "/etc/passwd").is_err());
        let page = save(&shots, &png(100, 9000), LONGEST_PAGE).unwrap();
        assert_eq!((page["width"].as_u64(), page["height"].as_u64()), (Some(89), Some(8000)), "a whole page keeps more");
        assert_eq!(attach(&web, page["path"].as_str().unwrap()).unwrap()["type"], "image");
    }

    #[test]
    fn pictures_an_agent_named_are_no_snapshots_to_make_room_for() {
        let dir = tempfile::tempdir().unwrap();
        let shots = dir.path().join("screenshots");
        std::fs::create_dir_all(&shots).unwrap();
        for n in 0..30 {
            std::fs::write(shots.join(format!("page{n}.png")), b"x").unwrap();
        }
        let saved = save(&shots, &png(10, 10), LONGEST).unwrap();
        assert!(std::path::Path::new(saved["path"].as_str().unwrap()).exists(), "the one just saved went to make room");
        for _ in 0..25 {
            save(&shots, &png(10, 10), LONGEST).unwrap();
        }
        let left = std::fs::read_dir(&shots).unwrap().count();
        assert_eq!(left, 30 + KEPT, "the named ones stay, and the newest snapshots");
    }

    /// A PDF saved with no path goes beside the snapshots, and the newest of those are kept as the snapshots are, apart
    /// from them.
    #[test]
    fn pdfs_wings_named_are_kept_as_snapshots_are_and_apart_from_them() {
        let dir = tempfile::tempdir().unwrap();
        let shots = dir.path().join("screenshots");
        let saved = save(&shots, &png(10, 10), LONGEST).unwrap();
        std::fs::write(shots.join("report.pdf"), b"%PDF").unwrap();
        let fresh = [name("pdf"), name("pdf")];
        assert!(fresh[0] != fresh[1] && fresh[0].ends_with(".pdf"), "each its own name");
        let names: Vec<String> = (0..KEPT + 5).map(|at| format!("{}x0.pdf", 1_700_000_000_000u64 + at as u64)).collect();
        for name in &names {
            std::fs::write(shots.join(name), b"%PDF").unwrap();
        }
        prune(&shots, "pdf", KEPT);
        let pdfs: Vec<String> = std::fs::read_dir(&shots).unwrap().map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned()).filter(|name| name.ends_with(".pdf")).collect();
        assert_eq!(pdfs.len(), KEPT + 1, "the newest, and the one an agent named");
        assert!(pdfs.contains(&"report.pdf".to_owned()) && pdfs.contains(names.last().unwrap()) && !pdfs.contains(&names[0]));
        assert!(std::path::Path::new(saved["path"].as_str().unwrap()).exists(), "no snapshot goes for them");
    }
}

//! A plugin that has `localFiles` may show a picture from a file on this computer, open a file in its default app and
//! show it in the file manager: `registerImageFile`, `openLocalFile` and `revealFile`. The files are named by the
//! plugin, like the screenshot Claude shares with `SendUserFile`, so they aren't limited to your projects.

use serde_json::Value;
use wings_plugins::permissions::may_use_local_files;

use super::Access;
use crate::page::plugin::LocalFileView;

/// The system's file manager as Wings' own texts name it, and what a button that shows a file there says.
const FILE_MANAGER: &str = if cfg!(target_os = "macos") {
    "Finder"
} else if cfg!(windows) {
    "File Explorer"
} else {
    "the file manager"
};
pub const SHOW_IN_FILE_MANAGER: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else if cfg!(windows) {
    "Show in File Explorer"
} else {
    "Show in file manager"
};

/// Kinds of file the system runs or installs when it opens them, on Windows with those `wings_plugins::runnable` lists.
/// Never opened for a plugin, whatever its permission.
const RUNS: &[&str] = &[
    "app", "command", "terminal", "tool", "workflow", "action", "scpt", "scptd", "applescript", "sh", "bash", "zsh", "pkg", "mpkg", "dmg", "jar", "webloc",
    "inetloc", "url", "desktop", "exe", "msi", "bat", "cmd", "ps1", "vbs", "lnk", "appimage", "saver", "prefpane", "workflowx", "shortcut",
];

/// The real path of the file `params.path` names: absolute, past `..` and links, and a plain file, or with
/// `folders` a folder.
fn file_of(access: &Access, call: &str, params: &Value, folders: bool) -> Result<std::path::PathBuf, String> {
    if !may_use_local_files(&access.plugin) {
        return Err(format!("{} may not use local files", access.plugin.manifest.id));
    }
    let path = params.get("path").and_then(Value::as_str).filter(|path| !path.is_empty() && path.len() <= 4096).ok_or_else(|| format!("{call} needs the file's full path"))?;
    let asked = std::path::Path::new(path);
    if !asked.is_absolute() {
        return Err(format!("{call} needs the file's full path"));
    }
    let what = if folders { "a file or folder" } else { "a file" };
    let real = Some(asked).filter(|_| access.may_look_at(path)).and_then(|asked| wings_plugins::paths::canonical(asked).ok());
    real.filter(|file| file.is_file() || (folders && file.is_dir())).ok_or_else(|| format!("{path} isn't {what}"))
}

/// `registerImageFile`: `id` and `path`. Reads the picture (png, jpeg, gif or webp of up to 5 MB, by its first bytes, not
/// its name) and keeps it for the plugin's `Image` nodes as `registerImage` does.
pub(super) fn register_image_file(access: &Access, params: &Value) -> Result<String, String> {
    let file = file_of(access, "registerImageFile", params, false)?;
    let id = params.get("id").and_then(Value::as_str).ok_or("registerImageFile takes an id and a path")?;
    #[cfg(feature = "ui")]
    if !crate::page::tree::valid_image_id(id) {
        return Err("an image id is up to 64 letters, digits, - and _".into());
    }
    #[cfg(feature = "ui")]
    {
        use std::io::Read;
        let limit = crate::page::images::MAX_BYTES as u64;
        let handle = std::fs::File::open(&file).map_err(|error| format!("Couldn't read {}: {error}", file.display()))?;
        if handle.metadata().map_err(|error| error.to_string())?.len() > limit {
            return Err("an image is limited to 5 MB".into());
        }
        let mut bytes = Vec::new();
        handle.take(limit + 1).read_to_end(&mut bytes).map_err(|error| format!("Couldn't read {}: {error}", file.display()))?;
        crate::page::images::register_bytes(&access.plugin.manifest.id, id, bytes)?;
    }
    #[cfg(not(feature = "ui"))]
    let _ = (file, id);
    Ok("null".into())
}

/// The most of a picture `saveImage` keeps, decoded: what `registerImage` keeps.
const SAVED_MAX_BYTES: usize = 5 * 1024 * 1024;

/// How long a saved picture stays: each save removes the plugin's saved pictures older than this.
const SAVED_KEPT: std::time::Duration = std::time::Duration::from_secs(24 * 60 * 60);

/// The extension of a png, jpeg, gif or webp by its first bytes.
fn picture_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [0xff, 0xd8, 0xff, ..] => Some("jpg"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("webp"),
        _ => None,
    }
}

/// `saveImage`: `data`, the base64 of a png, jpeg, gif or webp of up to 5 MB. Saves it as a file in a folder of the
/// system's temporary folder that is the plugin's, and answers the file's full path, so a program that reads files (a
/// subagent) can open a picture the plugin only holds in memory. The same picture is the same file, and a file stays a day.
pub(super) fn save_image(access: &Access, params: &Value) -> Result<String, String> {
    use base64::Engine;
    use sha2::{Digest, Sha256};
    if !may_use_local_files(&access.plugin) {
        return Err(format!("{} may not use local files", access.plugin.manifest.id));
    }
    let data = params.get("data").and_then(Value::as_str).filter(|data| !data.is_empty()).ok_or("saveImage needs the picture's base64")?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(data).map_err(|_| "saveImage needs base64")?;
    if bytes.len() > SAVED_MAX_BYTES {
        return Err("an image is limited to 5 MB".into());
    }
    let extension = picture_extension(&bytes).ok_or("saveImage saves a png, jpeg, gif or webp")?;
    let folder = std::env::temp_dir().join("wings-images").join(&access.plugin.manifest.id);
    std::fs::create_dir_all(&folder).map_err(|error| format!("Couldn't make {}: {error}", folder.display()))?;
    #[cfg(unix)]
    std::fs::set_permissions(&folder, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(|error| error.to_string())?;
    // Pictures of earlier chats go, so the folder stays small.
    for old in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
        let aged = old.metadata().and_then(|meta| meta.modified()).ok().and_then(|at| at.elapsed().ok()).is_some_and(|age| age > SAVED_KEPT);
        if aged && old.file_type().is_ok_and(|kind| kind.is_file()) {
            let _ = std::fs::remove_file(old.path());
        }
    }
    let digest = Sha256::digest(&bytes);
    let name = format!("{}.{extension}", digest[..8].iter().map(|byte| format!("{byte:02x}")).collect::<String>());
    let file = folder.join(name);
    std::fs::write(&file, &bytes).map_err(|error| format!("Couldn't save {}: {error}", file.display()))?;
    Ok(Value::String(file.to_string_lossy().into_owned()).to_string())
}

/// The most of a file the window shows itself. Past it a file of a kind the window shows gets a note and the two
/// buttons, and one of any other kind goes to its default app unread.
pub const MAX_SHOWN_BYTES: u64 = 1024 * 1024;

/// Whether the system would run or install `file` when it opens it: a kind in `RUNS`, or anything that can execute.
pub fn runs_when_opened(file: &std::path::Path) -> bool {
    let ext = file.extension().and_then(|ext| ext.to_str());
    let runs = ext.is_some_and(|ext| RUNS.iter().any(|kind| ext.eq_ignore_ascii_case(kind)));
    #[cfg(windows)]
    let runs = runs || wings_plugins::runnable::windows_runs(ext.unwrap_or_default(), &std::env::var("PATHEXT").unwrap_or_default());
    #[cfg(unix)]
    let runs = runs || std::fs::metadata(file).is_ok_and(|meta| std::os::unix::fs::PermissionsExt::mode(&meta.permissions()) & 0o111 != 0);
    runs
}

/// Whether `file` is a web page, which opens in Wings' Browser.
pub fn is_web_page(file: &std::path::Path) -> bool {
    file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "html" | "htm"))
}

/// Why a file `runs_when_opened` finds isn't opened.
pub fn refused_to_run(file: &std::path::Path) -> String {
    let why = if cfg!(windows) && file.extension().is_none_or(|ext| ext.is_empty()) { "has no file extension" } else { "is a program or script" };
    format!("{} {why}, so it isn't opened: show it in {FILE_MANAGER} instead", file.display())
}

/// What the window shows of `file` itself, read here (off the window's thread), or None when it goes elsewhere: a
/// page for a browser (`html`, `pdf`, `svg`: a web view never loads a `file:` address, `page::tree::web_address`), a file
/// that can't be read, and one that isn't text.
fn shown_in_wings(file: &std::path::Path) -> Option<LocalFileView> {
    use std::io::Read;
    #[derive(PartialEq)]
    enum Kind {
        Markdown,
        Text,
        Unknown,
    }
    let ext = file.extension().and_then(|ext| ext.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
    let kind = match ext.as_str() {
        "md" | "markdown" => Kind::Markdown,
        "txt" | "log" | "json" | "yaml" | "yml" | "toml" | "csv" => Kind::Text,
        "html" | "htm" | "pdf" | "svg" => return None,
        _ => Kind::Unknown,
    };
    let handle = std::fs::File::open(file).ok()?;
    let len = handle.metadata().ok()?.len();
    if len > MAX_SHOWN_BYTES {
        return (kind != Kind::Unknown).then_some(LocalFileView::TooLarge);
    }
    let mut bytes = Vec::new();
    handle.take(MAX_SHOWN_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_SHOWN_BYTES {
        return (kind != Kind::Unknown).then_some(LocalFileView::TooLarge);
    }
    let text = String::from_utf8(bytes).ok().filter(|text| !text.contains('\0'))?;
    Some(if kind == Kind::Markdown { LocalFileView::Markdown(text) } else { LocalFileView::Text(text) })
}

/// `openLocalFile` (`reveal` false) and `revealFile` (`reveal` true): `path`, which for `revealFile` may be a folder. Opening is refused for what the system
/// would run or install; the frame has checked that you just clicked. Opening shows a file the window can draw
/// (Markdown, text) in the window itself, a web page in Wings' Browser, and hands the rest to its default app.
pub(super) fn open(access: &Access, params: &Value, reveal: bool) -> Result<String, String> {
    let file = file_of(access, if reveal { "revealFile" } else { "openLocalFile" }, params, reveal)?;
    if !reveal {
        let runs = runs_when_opened(&file);
        // What Windows runs includes a project's own source, `.js` and `.py`, which Wings only shows as text.
        if !runs || cfg!(windows) {
            if let Some(view) = shown_in_wings(&file) {
                if access.env.show_local_file(&file, view).is_ok() {
                    return Ok("null".into());
                }
            }
        }
        if runs {
            return Err(refused_to_run(&file));
        }
        if is_web_page(&file) && access.env.open_web_file(&file).is_ok() {
            return Ok("null".into());
        }
    }
    access.env.open_local_file(&file, reveal)?;
    Ok("null".into())
}

#[cfg(all(test, feature = "ui"))]
mod tests {
    use std::fs;

    use serde_json::json;

    use crate::page::{
        images::{Shown, show},
        plugin::testing::{Caller, Rig, Seen},
    };

    const REFUSED: &str = "A page can open a file only right after you click or type in it";

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().canonicalize().unwrap().join(format!("wings-native-local-files-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn png(path: &std::path::Path) {
        image::RgbaImage::from_pixel(8, 8, image::Rgba([40, 90, 200, 255])).save_with_format(path, image::ImageFormat::Png).unwrap();
    }

    #[test]
    fn local_files_are_refused_without_the_permission() {
        let rig = Rig::new(json!({}), Vec::new());
        let dir = folder("denied");
        png(&dir.join("a.png"));
        let path = dir.join("a.png");
        assert!(rig.refuses("registerImageFile", json!({ "id": "denied0", "path": path })).ends_with("may not use local files"));
        let page = Caller::start(&rig.host);
        assert!(page.call_after_click("openLocalFile", json!({ "path": path })).unwrap_err().ends_with("may not use local files"));
        assert!(page.call_after_click("revealFile", json!({ "path": path })).unwrap_err().ends_with("may not use local files"));
        assert!(matches!(show("probe", "denied0", 64, None), Shown::Missing));
        assert_eq!(rig.env.seen(), []);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_file_is_registered_and_what_is_not_a_picture_or_is_too_big_is_refused() {
        let rig = Rig::new(json!({ "permissions": { "localFiles": true } }), Vec::new());
        let dir = folder("pictures");
        png(&dir.join("shot.png"));
        // The bytes decide, not the name.
        png(&dir.join("shot.txt"));
        fs::write(dir.join("notes.png"), "just words").unwrap();
        fs::write(dir.join("big.png"), vec![0u8; 5 * 1024 * 1024 + 1]).unwrap();
        rig.allows("registerImageFile", json!({ "id": "i0", "path": dir.join("shot.png") }));
        assert!(!matches!(show("probe", "i0", 64, None), Shown::Missing));
        rig.allows("registerImageFile", json!({ "id": "i1", "path": dir.join("shot.txt") }));
        assert!(rig.refuses("registerImageFile", json!({ "id": "i2", "path": dir.join("notes.png") })).contains("not a png"));
        assert!(rig.refuses("registerImageFile", json!({ "id": "i3", "path": dir.join("big.png") })).contains("5 MB"));
        assert!(rig.refuses("registerImageFile", json!({ "id": "i4", "path": dir })).ends_with("isn't a file"));
        assert!(rig.refuses("registerImageFile", json!({ "id": "i4", "path": dir.join("gone.png") })).ends_with("isn't a file"));
        assert_eq!(rig.refuses("registerImageFile", json!({ "id": "i4", "path": "shot.png" })), "registerImageFile needs the file's full path");
        assert!(rig.refuses("registerImageFile", json!({ "id": "../x", "path": dir.join("shot.png") })).contains("image id"));
        for id in ["i2", "i3", "i4"] {
            assert!(matches!(show("probe", id, 64, None), Shown::Missing), "{id}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_is_saved_as_a_file_that_is_read_back_and_what_is_not_a_picture_is_refused() {
        use base64::Engine;
        let denied = Rig::new(json!({}), Vec::new());
        assert!(denied.refuses("saveImage", json!({ "data": "iVBORw0KGgo=" })).ends_with("may not use local files"));
        let rig = Rig::new(json!({ "permissions": { "localFiles": true } }), Vec::new());
        let dir = folder("saved");
        png(&dir.join("shot.png"));
        let bytes = fs::read(dir.join("shot.png")).unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        let path = rig.allows("saveImage", json!({ "data": data }));
        let path = std::path::PathBuf::from(path.as_str().unwrap());
        assert!(path.is_absolute() && path.extension().unwrap() == "png");
        assert_eq!(fs::read(&path).unwrap(), bytes);
        // The same picture is the same file.
        assert_eq!(rig.allows("saveImage", json!({ "data": data })), json!(path));
        assert!(rig.refuses("saveImage", json!({ "data": base64::engine::general_purpose::STANDARD.encode("just words") })).contains("png, jpeg"));
        assert!(rig.refuses("saveImage", json!({ "data": "not base64!" })).contains("base64"));
        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_opens_in_its_app_or_in_finder_only_right_after_a_click_and_a_program_never_opens() {
        let rig = Rig::new(json!({ "permissions": { "localFiles": true } }), Vec::new());
        let dir = folder("open");
        let (page_file, program, script) = (dir.join("paper.pdf"), dir.join("run"), dir.join("x.command"));
        for file in [&page_file, &program, &script] {
            fs::write(file, "x").unwrap();
        }
        #[cfg(unix)]
        fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        let page = Caller::start(&rig.host);
        assert_eq!(page.call("openLocalFile", json!({ "path": page_file })), Err(REFUSED.into()));
        assert_eq!(page.call("revealFile", json!({ "path": page_file })), Err("A page can show a file only right after you click or type in it".into()));
        assert_eq!(page.call_after_click("openLocalFile", json!({ "path": page_file })), Ok(serde_json::Value::Null));
        assert_eq!(page.call_after_click("revealFile", json!({ "path": page_file })), Ok(serde_json::Value::Null));
        assert!(page.call_after_click("openLocalFile", json!({ "path": script })).unwrap_err().contains("program or script"));
        #[cfg(unix)]
        assert!(page.call_after_click("openLocalFile", json!({ "path": program })).unwrap_err().contains("program or script"));
        // Showing a program in Finder is fine.
        assert_eq!(page.call_after_click("revealFile", json!({ "path": script })), Ok(serde_json::Value::Null));
        assert!(page.call_after_click("openLocalFile", json!({ "path": dir })).unwrap_err().ends_with("isn't a file"));
        // So is showing a folder, as the chat's folder button does.
        assert_eq!(page.call_after_click("revealFile", json!({ "path": dir })), Ok(serde_json::Value::Null));
        assert_eq!(rig.env.seen().last(), Some(&Seen::Local(dir.canonicalize().unwrap(), true)));
        assert!(page.call_after_click("revealFile", json!({ "path": dir.join("gone") })).unwrap_err().ends_with("isn't a file or folder"));
        let real = page_file.canonicalize().unwrap();
        assert_eq!(rig.env.seen()[..2], [Seen::Local(real.clone(), false), Seen::Local(real, true)]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn markdown_text_and_web_pages_open_in_wings_and_everything_else_in_its_default_app() {
        let rig = Rig::new(json!({ "permissions": { "localFiles": true } }), Vec::new());
        let dir = folder("shown");
        let page = Caller::start(&rig.host);
        let files = [
            ("report.md", "# Report\n\nWords.".as_bytes().to_vec()),
            ("notes.markdown", b"- one".to_vec()),
            ("run.log", b"a\nb".to_vec()),
            ("data.json", b"{}".to_vec()),
            ("main.rs", b"fn main() {}".to_vec()),
            ("empty.txt", Vec::new()),
            ("page.html", b"<p>x</p>".to_vec()),
            ("OLD.HTM", b"<p>x</p>".to_vec()),
            ("paper.pdf", b"%PDF-1.4".to_vec()),
            ("art.svg", b"<svg/>".to_vec()),
            ("photo.png", vec![0x89, b'P', b'N', b'G', 0, 1, 2]),
            ("blob.bin", vec![b'a', 0, b'b']),
            ("latin.txt", vec![0xe9, 0xe8]),
            ("big.md", vec![b'a'; super::MAX_SHOWN_BYTES as usize + 1]),
            ("big.bin", vec![b'a'; super::MAX_SHOWN_BYTES as usize + 1]),
            ("edge.txt", vec![b'a'; super::MAX_SHOWN_BYTES as usize]),
        ];
        for (name, bytes) in &files {
            fs::write(dir.join(name), bytes).unwrap();
            assert_eq!(page.call_after_click("openLocalFile", json!({ "path": dir.join(name) })), Ok(serde_json::Value::Null), "{name}");
        }
        let seen = rig.env.seen();
        let real = |name: &str| dir.join(name).canonicalize().unwrap();
        let shown = |name: &str, view| Seen::Shown(real(name), view);
        let local = |name: &str| Seen::Local(real(name), false);
        use crate::page::plugin::LocalFileView::{Markdown, Text, TooLarge};
        assert_eq!(
            seen,
            [
                shown("report.md", Markdown("# Report\n\nWords.".into())),
                shown("notes.markdown", Markdown("- one".into())),
                shown("run.log", Text("a\nb".into())),
                shown("data.json", Text("{}".into())),
                shown("main.rs", Text("fn main() {}".into())),
                shown("empty.txt", Text(String::new())),
                Seen::WebFile(real("page.html")),
                Seen::WebFile(real("OLD.HTM")),
                local("paper.pdf"),
                local("art.svg"),
                local("photo.png"),
                local("blob.bin"),
                local("latin.txt"),
                shown("big.md", TooLarge),
                local("big.bin"),
                shown("edge.txt", Text("a".repeat(super::MAX_SHOWN_BYTES as usize))),
            ]
        );
        // Showing it in Finder is still Finder, whatever the kind.
        assert_eq!(page.call_after_click("revealFile", json!({ "path": dir.join("report.md") })), Ok(serde_json::Value::Null));
        assert_eq!(rig.env.seen().last(), Some(&Seen::Local(real("report.md"), true)));
        let _ = fs::remove_dir_all(&dir);
    }
}

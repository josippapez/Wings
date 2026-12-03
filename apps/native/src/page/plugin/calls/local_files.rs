//! A plugin that has `localFiles` may show a picture from a file on this computer, open a file in its default app and
//! show it in the file manager: `registerImageFile`, `openLocalFile` and `revealFile`. The files are named by the
//! plugin, like the screenshot Claude shares with `SendUserFile`, so they aren't limited to your projects.

use serde_json::Value;
use wings_plugins::permissions::may_use_local_files;

use super::Access;

/// Kinds of file the system runs or installs when it opens them. Never opened for a plugin, whatever its permission.
const RUNS: &[&str] = &[
    "app", "command", "terminal", "tool", "workflow", "action", "scpt", "scptd", "applescript", "sh", "bash", "zsh", "pkg", "mpkg", "dmg", "jar", "webloc",
    "inetloc", "url", "desktop", "exe", "msi", "bat", "cmd", "ps1", "vbs", "lnk", "appimage", "saver", "prefpane", "workflowx", "shortcut",
];

/// The real path of the file `params.path` names: absolute, past `..` and links, and a plain file.
fn file_of(access: &Access, call: &str, params: &Value) -> Result<std::path::PathBuf, String> {
    if !may_use_local_files(&access.plugin) {
        return Err(format!("{} may not use local files", access.plugin.manifest.id));
    }
    let path = params.get("path").and_then(Value::as_str).filter(|path| !path.is_empty() && path.len() <= 4096).ok_or_else(|| format!("{call} needs the file's full path"))?;
    let asked = std::path::Path::new(path);
    if !asked.is_absolute() {
        return Err(format!("{call} needs the file's full path"));
    }
    asked.canonicalize().ok().filter(|file| file.is_file()).ok_or_else(|| format!("{path} isn't a file"))
}

/// `registerImageFile`: `id` and `path`. Reads the picture (png, jpeg, gif or webp of up to 5 MB, by its first bytes, not
/// its name) and keeps it for the plugin's `Image` nodes as `registerImage` does.
pub(super) fn register_image_file(access: &Access, params: &Value) -> Result<String, String> {
    let file = file_of(access, "registerImageFile", params)?;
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

/// `openLocalFile` (`reveal` false) and `revealFile` (`reveal` true): `path`. Opening is refused for what the system
/// would run or install; the frame has checked that you just clicked.
pub(super) fn open(access: &Access, params: &Value, reveal: bool) -> Result<String, String> {
    let file = file_of(access, if reveal { "revealFile" } else { "openLocalFile" }, params)?;
    if !reveal {
        let runs = file.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| RUNS.iter().any(|kind| ext.eq_ignore_ascii_case(kind)));
        #[cfg(unix)]
        let runs = runs || std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&file).map_err(|error| error.to_string())?.permissions()) & 0o111 != 0;
        if runs {
            return Err(format!("{} is a program or script, so it isn't opened: show it in Finder instead", file.display()));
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
    fn a_file_opens_in_its_app_or_in_finder_only_right_after_a_click_and_a_program_never_opens() {
        let rig = Rig::new(json!({ "permissions": { "localFiles": true } }), Vec::new());
        let dir = folder("open");
        let (page_file, program, script) = (dir.join("page.html"), dir.join("run"), dir.join("x.command"));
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
        let real = page_file.canonicalize().unwrap();
        assert_eq!(rig.env.seen()[..2], [Seen::Local(real.clone(), false), Seen::Local(real, true)]);
        let _ = fs::remove_dir_all(&dir);
    }
}

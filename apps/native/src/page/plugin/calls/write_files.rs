//! A plugin whose manifest lists file names in `writeFiles` may save text to a file of one of those names with
//! `writeTextFile`: `path`, the file's full path, and `text`. The name is what the plugin was approved for (an
//! instruction file like `CLAUDE.md`), the folder is the plugin's to choose, like the files `localFiles` opens. The frame
//! has checked that you just clicked.

use std::{fs, io::Write, path::Path};

use serde_json::Value;
use wings_plugins::permissions::may_write_file;

use super::Access;

/// The most text one write saves.
const MAX_BYTES: usize = 1_000_000;

/// The file name of `path` when the plugin may write it.
fn allowed<'a>(access: &Access, path: &'a Path) -> Result<&'a str, String> {
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    if !may_write_file(&access.plugin, name) {
        return Err(format!("{} may not write {}", access.plugin.manifest.id, if name.is_empty() { "this file" } else { name }));
    }
    Ok(name)
}

/// `writeTextFile`: replaces the file at `path`, or makes it, with `text`, all at once: the text goes to a file beside it
/// that then takes its place, so a failed write leaves the old file. A link to another file is written through only when
/// that file's name is one the plugin may write too.
pub(super) fn write_text_file(access: &Access, params: &Value) -> Result<String, String> {
    let path = params.get("path").and_then(Value::as_str).filter(|path| !path.is_empty() && path.len() <= 4096).ok_or("writeTextFile needs the file's full path")?;
    let text = params.get("text").and_then(Value::as_str).ok_or("writeTextFile needs the text to save")?;
    if text.len() > MAX_BYTES {
        return Err("writeTextFile saves up to 1 MB".into());
    }
    let asked = Path::new(path);
    if !asked.is_absolute() {
        return Err("writeTextFile needs the file's full path".into());
    }
    allowed(access, asked)?;
    if !access.may_look_at(path) {
        return Err(format!("The folder of {path} isn't there"));
    }
    let mut target = asked.to_path_buf();
    match fs::symlink_metadata(&target) {
        Ok(meta) if meta.file_type().is_symlink() => {
            target = target.canonicalize().map_err(|error| format!("Couldn't follow {path}: {error}"))?;
            allowed(access, &target)?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Couldn't reach {path}: {error}")),
    }
    if target.exists() && !target.is_file() {
        return Err(format!("{} isn't a file", target.display()));
    }
    let folder = target.parent().and_then(|folder| folder.canonicalize().ok()).filter(|folder| folder.is_dir()).ok_or_else(|| format!("The folder of {path} isn't there"))?;
    let name = target.file_name().and_then(|name| name.to_str()).unwrap_or_default().to_owned();
    let target = folder.join(&name);
    let beside = folder.join(format!(".{name}.wings-{}.tmp", std::process::id()));
    // `create_new` refuses a file or a link already at that name, so a link planted there can't send the text elsewhere.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&beside)
        .map_err(|error| format!("Couldn't save {}: {error}", target.display()))?;
    let saved = (|| {
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        if let Ok(meta) = fs::metadata(&target) {
            fs::set_permissions(&beside, meta.permissions())?;
        }
        fs::rename(&beside, &target)
    })();
    if let Err(error) = saved {
        let _ = fs::remove_file(&beside);
        return Err(format!("Couldn't save {}: {error}", target.display()));
    }
    Ok("null".into())
}

#[cfg(all(test, feature = "ui"))]
mod tests {
    use serde_json::json;

    use crate::page::plugin::testing::{Caller, Rig};

    const REFUSED: &str = "A page can save a file only right after you click or type in it";

    fn folder(name: &str) -> std::path::PathBuf {
        let folder = std::env::temp_dir().canonicalize().unwrap().join(format!("wings-native-write-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn rig(names: &[&str]) -> Rig {
        Rig::new(json!({ "permissions": { "writeFiles": names } }), Vec::new())
    }

    #[test]
    fn a_file_is_saved_only_by_name_and_only_right_after_a_click() {
        let dir = folder("click");
        let file = dir.join("CLAUDE.md");
        std::fs::write(&file, "old").unwrap();
        // No `writeFiles`: nothing is written, whatever the click.
        let denied = Rig::new(json!({}), Vec::new());
        let page = Caller::start(&denied.host);
        assert!(page.call_after_click("writeTextFile", json!({ "path": file, "text": "new" })).unwrap_err().ends_with("may not write CLAUDE.md"));
        let rig = rig(&["CLAUDE.md"]);
        let page = Caller::start(&rig.host);
        assert_eq!(page.call("writeTextFile", json!({ "path": file, "text": "new" })), Err(REFUSED.into()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(page.call_after_click("writeTextFile", json!({ "path": file, "text": "new\nlines\n" })), Ok(serde_json::Value::Null));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\nlines\n");
        // A name the plugin wasn't approved for, in the same folder.
        let other = dir.join("notes.md");
        assert!(page.call_after_click("writeTextFile", json!({ "path": other, "text": "x" })).unwrap_err().ends_with("may not write notes.md"));
        assert!(!other.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_is_made_and_a_bad_path_or_text_is_refused() {
        let dir = folder("make");
        let rig = rig(&["CLAUDE.md"]);
        let page = Caller::start(&rig.host);
        assert_eq!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md"), "text": "# New" })), Ok(serde_json::Value::Null));
        assert_eq!(std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), "# New");
        assert!(std::fs::read_dir(&dir).unwrap().all(|entry| !entry.unwrap().file_name().to_string_lossy().ends_with(".tmp")), "no file left beside it");
        // A link planted where the text is written first is refused, and what it points at stays as it was.
        #[cfg(unix)]
        {
            let elsewhere = dir.join("elsewhere.txt");
            std::fs::write(&elsewhere, "keep").unwrap();
            std::os::unix::fs::symlink(&elsewhere, dir.join(format!(".CLAUDE.md.wings-{}.tmp", std::process::id()))).unwrap();
            assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md"), "text": "evil" })).unwrap_err().contains("Couldn't save"));
            assert_eq!(std::fs::read_to_string(&elsewhere).unwrap(), "keep");
            assert_eq!(std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), "# New");
            std::fs::remove_file(dir.join(format!(".CLAUDE.md.wings-{}.tmp", std::process::id()))).unwrap();
        }
        assert_eq!(page.call_after_click("writeTextFile", json!({ "path": "CLAUDE.md", "text": "x" })), Err("writeTextFile needs the file's full path".into()));
        assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("gone/CLAUDE.md"), "text": "x" })).unwrap_err().contains("isn't there"));
        assert_eq!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md") })), Err("writeTextFile needs the text to save".into()));
        let big = "x".repeat(1_000_001);
        assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md"), "text": big })).unwrap_err().contains("1 MB"));
        assert_eq!(std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap(), "# New");
        // A folder named like the file is no file.
        std::fs::create_dir(dir.join("sub")).unwrap();
        std::fs::create_dir(dir.join("sub").join("CLAUDE.md")).unwrap();
        assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("sub/CLAUDE.md"), "text": "x" })).unwrap_err().ends_with("isn't a file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_written_through_only_to_a_file_the_plugin_may_write() {
        let dir = folder("link");
        std::fs::write(dir.join("AGENTS.md"), "agents").unwrap();
        std::fs::write(dir.join("secret.txt"), "keep").unwrap();
        std::os::unix::fs::symlink(dir.join("AGENTS.md"), dir.join("CLAUDE.md")).unwrap();
        std::fs::create_dir(dir.join("b")).unwrap();
        std::os::unix::fs::symlink(dir.join("secret.txt"), dir.join("b/CLAUDE.md")).unwrap();
        let page_of = |names: &[&str]| {
            let rig = rig(names);
            let page = Caller::start(&rig.host);
            (rig, page)
        };
        let (_keep, page) = page_of(&["CLAUDE.md"]);
        assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md"), "text": "x" })).unwrap_err().ends_with("may not write AGENTS.md"));
        assert!(page.call_after_click("writeTextFile", json!({ "path": dir.join("b/CLAUDE.md"), "text": "x" })).unwrap_err().ends_with("may not write secret.txt"));
        assert_eq!(std::fs::read_to_string(dir.join("secret.txt")).unwrap(), "keep");
        let (_keep, page) = page_of(&["CLAUDE.md", "AGENTS.md"]);
        assert_eq!(page.call_after_click("writeTextFile", json!({ "path": dir.join("CLAUDE.md"), "text": "shared" })), Ok(serde_json::Value::Null));
        assert_eq!(std::fs::read_to_string(dir.join("AGENTS.md")).unwrap(), "shared");
        assert!(std::fs::symlink_metadata(dir.join("CLAUDE.md")).unwrap().file_type().is_symlink(), "the link stays");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

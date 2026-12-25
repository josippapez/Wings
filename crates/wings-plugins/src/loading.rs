//! Finds plugin folders and reads and checks each one: its manifest, its files and its icon.

use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    exec::exec_entry,
    fetch::{fetch_rule, https_prefix_ok, open_url_prefix_ok, valid_secret_name},
    log_line,
    manifest::{
        Contributes, Manifest, Permissions, Plugin, SectionSort, BLOCK_MIN_HEIGHT, HOOK_EVENTS, RETIRED_HOOK_EVENTS, MAX_BLOCKS, MAX_LINKS, MAX_MCP_INSTRUCTIONS, MAX_SESSION_PROVIDERS, MAX_SETTINGS_PAGES, PANEL_ICONS,
        POPOVER_HEIGHT, POPOVER_WIDTH, RESUMABLE_AGENTS, UI_KINDS, VIEW_PLACES,
    },
    panes::plain_word,
    paths::file_name_ok,
    post::post_entry,
    wings_version,
};

/// The largest icon file Wings reads.
pub const ICON_MAX_BYTES: u64 = 32 * 1024;

/// Reads and checks a plugin's icon: a relative path to an SVG file inside the plugin folder, up to `ICON_MAX_BYTES`.
/// The markup is only ever handed to the UI as an image (a CSS mask), never as part of the page.
fn load_icon(dir: &Path, relative: &str) -> Result<String, String> {
    use std::path::Component;
    let path = Path::new(relative);
    let plain = path.components().all(|c| matches!(c, Component::Normal(_)));
    if relative.is_empty() || !plain || relative.contains('\\') || !relative.to_ascii_lowercase().ends_with(".svg") {
        return Err(format!("icon {relative:?} must be a relative path to an .svg file in the plugin folder, like icon.svg"));
    }
    let file = resolve(dir, relative).filter(|f| f.is_file()).ok_or_else(|| format!("icon {relative:?} isn't a file in the plugin folder"))?;
    let mut bytes = Vec::new();
    fs::File::open(&file).and_then(|f| f.take(ICON_MAX_BYTES + 1).read_to_end(&mut bytes)).map_err(|e| format!("icon {relative:?}: {e}"))?;
    if bytes.len() as u64 > ICON_MAX_BYTES {
        return Err(format!("icon {relative:?} is over {} KB", ICON_MAX_BYTES / 1024));
    }
    let text = String::from_utf8(bytes).map_err(|_| format!("icon {relative:?} isn't UTF-8 text"))?;
    if !is_svg(&text) {
        return Err(format!("icon {relative:?} isn't an SVG: its root element must be <svg>"));
    }
    Ok(text)
}

/// Whether the document's root element is `svg`, after an optional BOM, XML declaration, comments and doctype.
fn is_svg(text: &str) -> bool {
    let mut rest = text.trim_start_matches('\u{feff}').trim_start();
    loop {
        let skip = if rest.starts_with("<?") {
            rest.find("?>").map(|i| i + 2)
        } else if rest.starts_with("<!--") {
            rest.find("-->").map(|i| i + 3)
        } else if rest.len() >= 9 && rest[..9].eq_ignore_ascii_case("<!doctype") {
            // A doctype may hold an internal subset in [...]; Wings never expands entities, but doesn't read past one.
            if rest.contains('[') {
                return false;
            } else {
                rest.find('>').map(|i| i + 1)
            }
        } else {
            break;
        };
        match skip {
            Some(n) => rest = rest[n..].trim_start(),
            None => return false,
        }
    }
    rest.strip_prefix("<svg").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')) && rest.contains('>')
}

const API_VERSION: u32 = 1;

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn version_parts(version: &str) -> Option<Vec<u64>> {
    version.trim().trim_start_matches('v').split('.').map(|p| p.parse().ok()).collect()
}

/// Whether this Wings is at least `min`, a version like `0.1.12`.
pub fn runs_on_this_wings(min: &str) -> Result<bool, String> {
    let min = version_parts(min).ok_or_else(|| format!("minWingsVersion {min:?} isn't a version like 0.1.12"))?;
    Ok(version_parts(wings_version()).expect("Wings' own version") >= min)
}

/// Loads every plugin folder under `roots`. Broken or incompatible plugins are skipped with a log line.
pub fn discover(roots: &[PathBuf]) -> HashMap<String, Plugin> {
    let mut found = HashMap::new();
    for root in roots {
        let Ok(entries) = fs::read_dir(root) else { continue };
        for entry in entries.flatten() {
            let dir = entry.path();
            match load(&dir) {
                Ok(plugin) => {
                    found.entry(plugin.manifest.id.clone()).or_insert(plugin);
                }
                Err(e) if dir.join("wings-plugin.json").exists() => log_line!("[plugins] skipped {}: {e}", dir.display()),
                Err(_) => {}
            }
        }
    }
    found
}

pub fn load(dir: &Path) -> Result<Plugin, String> {
    let text = fs::read_to_string(dir.join("wings-plugin.json")).map_err(|e| e.to_string())?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // The id names the plugin's folder and its storage files.
    if !valid_id(&manifest.id) || !file_name_ok(&manifest.id, cfg!(windows)) {
        return Err(format!("invalid id {:?}", manifest.id));
    }
    if manifest.api != API_VERSION {
        return Err(format!("needs plugin API {}, this Wings has {API_VERSION}", manifest.api));
    }
    if let Some(min) = &manifest.min_wings_version {
        if !runs_on_this_wings(min)? {
            return Err(format!("needs Wings {min} or newer, this is {}", wings_version()));
        }
    }
    checked(dir, manifest)
}

/// What an install checks of a manifest past its id, API and Wings version.
fn checked(dir: &Path, manifest: Manifest) -> Result<Plugin, String> {
    let main = inside_only(&manifest.main, cfg!(windows)).ok_or("main is outside the plugin folder")?;
    if !dir.join(main).is_file() {
        // A TypeScript plugin's repo holds its source, and its built files come in its release.
        return Err(if dir.join("src").is_dir() {
            format!("{} isn't built. Install the plugin from a release, or run `cargo wings-plugin build` in its folder", manifest.main)
        } else {
            format!("{} is missing", manifest.main)
        });
    }
    resolve(dir, &manifest.main).ok_or("main is outside the plugin folder")?;
    check_contributes(dir, &manifest.contributes)?;
    check_permissions(&manifest.permissions)?;
    // After the permissions, so a manifest with both wrong reports the permission.
    for panel in &manifest.contributes.panels {
        check_entry("panel", &panel.id, &panel.title, &panel.icon, false)?;
        if !panel.url.starts_with("https://") || url::Url::parse(&panel.url).is_err() {
            return Err(format!("panel url {:?} must be an https URL", panel.url));
        }
    }
    let icon_svg = manifest.icon.as_deref().map(|icon| load_icon(dir, icon)).transpose()?;
    Ok(Plugin { manifest, dir: dir.to_path_buf(), icon_svg })
}

/// A sidebar's, view's, project section's, block's or panel's id, title and icon, all checked the same way.
fn check_entry(kind: &str, id: &str, title: &str, icon: &str, used_twice: bool) -> Result<(), String> {
    if !valid_id(id) || title.is_empty() || title.len() > 40 {
        return Err(format!("{kind} {id:?} needs an id like a plugin id and a title up to 40 characters"));
    }
    if used_twice {
        return Err(format!("{kind} id {id:?} is used twice"));
    }
    if !icon.is_empty() && !PANEL_ICONS.iter().any(|i| i == icon) {
        return Err(format!("{kind} icon {icon:?} must be one of {:?}, or left out to use the plugin icon", PANEL_ICONS.as_slice()));
    }
    Ok(())
}

fn check_page(dir: &Path, kind: &str, page: &str) -> Result<(), String> {
    resolve(dir, page).map(drop).ok_or_else(|| format!("{kind} page {page:?} isn't in the plugin folder"))
}

/// Everything in `contributes` but its panels' entries, which `load` checks after the permissions.
fn check_contributes(dir: &Path, contributes: &Contributes) -> Result<(), String> {
    if let Some(kind) = contributes.ui.iter().find(|k| !UI_KINDS.contains(&k.as_str())) {
        return Err(format!("unknown ui {kind:?}, expected one of {UI_KINDS:?}"));
    }
    if let Some(event) = contributes.hooks.iter().find(|e| !HOOK_EVENTS.contains(&e.as_str()) && !RETIRED_HOOK_EVENTS.contains(&e.as_str())) {
        return Err(format!("unknown hook {event:?}, expected one of {HOOK_EVENTS:?}"));
    }
    // Up to 60 so `<plugin id>__<tool>` stays within MCP's 128 characters.
    let tool_name = |n: &str| !n.is_empty() && n.len() <= 60 && n.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_');
    if let Some(tool) = contributes.mcp_tools.iter().find(|t| !tool_name(&t.name)) {
        return Err(format!("MCP tool name {:?} must be up to 60 lowercase letters, digits and _", tool.name));
    }
    if let Some(tool) = contributes.mcp_tools.iter().find(|t| t.input_schema.get("type").and_then(Value::as_str) != Some("object")) {
        return Err(format!("MCP tool {:?} needs an inputSchema with \"type\": \"object\"", tool.name));
    }
    if contributes.mcp_instructions.chars().count() > MAX_MCP_INSTRUCTIONS {
        return Err(format!("mcpInstructions is up to {MAX_MCP_INSTRUCTIONS} characters"));
    }
    if contributes.panels.len() > 3 {
        return Err("at most 3 panels".into());
    }
    if contributes.sidebars.len() > 3 {
        return Err("at most 3 sidebars".into());
    }
    for sidebar in &contributes.sidebars {
        check_entry("sidebar", &sidebar.id, &sidebar.title, &sidebar.icon, false)?;
        check_page(dir, "sidebar", &sidebar.page)?;
        if let Some(popover) = &sidebar.popover {
            let ((w0, w1), (h0, h1)) = (POPOVER_WIDTH, POPOVER_HEIGHT);
            if !(w0..=w1).contains(&popover.width) || !(h0..=h1).contains(&popover.height) {
                return Err(format!("sidebar {:?} popover must be {w0} to {w1} wide and {h0} to {h1} high", sidebar.id));
            }
            check_page(dir, "popover", &popover.page)?;
        }
    }
    if contributes.views.len() > 3 {
        return Err("at most 3 views".into());
    }
    for view in &contributes.views {
        // Sidebars and views share title bar buttons, `setSidebarLabel` and `openView`, so they share ids too.
        let uses = contributes.sidebars.iter().filter(|s| s.id == view.id).count() + contributes.views.iter().filter(|v| v.id == view.id).count();
        check_entry("view", &view.id, &view.title, &view.icon, uses > 1)?;
        let unique = view.opens.iter().enumerate().all(|(i, o)| !view.opens[..i].contains(o));
        if view.opens.is_empty() || !unique || view.opens.iter().any(|o| !VIEW_PLACES.contains(&o.as_str())) {
            return Err(format!("view {:?} opens must list some of {VIEW_PLACES:?}, each once", view.id));
        }
        if (view.new_tab || view.multiple || view.no_project) && !view.opens.iter().any(|o| o == "tab") {
            return Err(format!("view {:?} sets newTab, multiple or noProject, which need \"tab\" in opens", view.id));
        }
        if !view.resumes.is_empty() {
            if !view.opens.iter().any(|o| o == "tab") {
                return Err(format!("view {:?} sets resumes, which needs \"tab\" in opens", view.id));
            }
            if view.resumes.iter().any(|agent| !RESUMABLE_AGENTS.contains(&agent.as_str())) {
                return Err(format!("view {:?} resumes must list some of {RESUMABLE_AGENTS:?}", view.id));
            }
        }
        check_page(dir, "view", &view.page)?;
    }
    if contributes.project_sections.len() > 8 {
        return Err("at most 8 project sections".into());
    }
    for (i, section) in contributes.project_sections.iter().enumerate() {
        let used_twice = contributes.project_sections[..i].iter().any(|s| s.id == section.id);
        check_entry("project section", &section.id, &section.title, &section.icon, used_twice)?;
        if !section.all.is_empty() && !contributes.views.iter().any(|v| v.id == section.all && v.opens.iter().any(|o| o == "tab")) {
            return Err(format!("project section {:?} names {:?} as its all view, which isn't one of the views that open as a tab", section.id, section.all));
        }
        if let Some(new) = &section.new {
            if !contributes.views.iter().any(|v| v.id == new.view && v.opens.iter().any(|o| o == "tab")) {
                return Err(format!("project section {:?} names {:?} as its new view, which isn't one of the views that open as a tab", section.id, new.view));
            }
            if new.label.is_empty() || new.label.len() > 40 {
                return Err(format!("project section {:?}: its new button's label is 1 to 40 characters", section.id));
            }
        }
        let sort_ok =
            |(j, o): (usize, &SectionSort)| valid_id(&o.id) && !o.label.is_empty() && o.label.len() <= 40 && !section.sorts[..j].iter().any(|p| p.id == o.id);
        if section.sorts.len() > 8 || !section.sorts.iter().enumerate().all(sort_ok) {
            return Err(format!("project section {:?} sorts: at most 8, each with its own id like a plugin id and a label up to 40 characters", section.id));
        }
    }
    if contributes.blocks.len() > MAX_BLOCKS {
        return Err(format!("at most {MAX_BLOCKS} blocks"));
    }
    for (i, block) in contributes.blocks.iter().enumerate() {
        let used_twice = contributes.blocks[..i].iter().any(|b| b.id == block.id);
        check_entry("block", &block.id, &block.title, &block.icon, used_twice)?;
        let (lo, hi) = BLOCK_MIN_HEIGHT;
        if block.min_height.is_some_and(|h| !(lo..=hi).contains(&h)) {
            return Err(format!("block {:?} minHeight must be {lo} to {hi}", block.id));
        }
        check_page(dir, "block", &block.page)?;
    }
    if let Some(settings) = &contributes.settings {
        check_page(dir, "settings", &settings.page)?;
        if settings.pages.len() > MAX_SETTINGS_PAGES {
            return Err(format!("at most {MAX_SETTINGS_PAGES} settings pages"));
        }
        for (i, page) in settings.pages.iter().enumerate() {
            let used_twice = settings.pages[..i].iter().any(|p| p.id == page.id);
            check_entry("settings page", &page.id, &page.title, &page.icon, used_twice)?;
        }
    }
    if contributes.session_providers.len() > MAX_SESSION_PROVIDERS {
        return Err(format!("at most {MAX_SESSION_PROVIDERS} session providers"));
    }
    for (i, provider) in contributes.session_providers.iter().enumerate() {
        let used_twice = contributes.session_providers[..i].iter().any(|p| p.id == provider.id);
        check_entry("session provider", &provider.id, &provider.name, &provider.icon, used_twice)?;
    }
    if contributes.links.len() > MAX_LINKS {
        return Err(format!("at most {MAX_LINKS} links"));
    }
    for (i, link) in contributes.links.iter().enumerate() {
        let used_twice = contributes.links[..i].iter().any(|l| l.id == link.id);
        check_entry("link", &link.id, &link.title, "", used_twice)?;
        crate::links::compile(&link.pattern).map_err(|error| format!("link {:?}: {error}", link.id))?;
        let tab_view = contributes.views.iter().any(|v| v.id == link.view && v.opens.iter().any(|o| o == "tab"));
        let arg = !link.arg.is_empty() && link.arg.len() <= 32 && link.arg.bytes().all(|b| b.is_ascii_alphanumeric());
        let opens_view = !link.url && tab_view && arg;
        let opens_url = link.url && link.view.is_empty() && link.arg.is_empty();
        if !opens_view && !opens_url {
            return Err(format!(
                "link {:?} opens one of the plugin's views that open as a tab, with an arg of up to 32 letters and digits, or with url: true the text itself",
                link.id
            ));
        }
    }
    Ok(())
}

fn check_permissions(permissions: &Permissions) -> Result<(), String> {
    if let Some(entry) = permissions.open_url.iter().find(|e| !open_url_prefix_ok(e)) {
        return Err(format!(
            "openUrl entry {entry:?} must be https:// for any page, an https URL with a path like https://example.com/, or http://localhost: for this computer"
        ));
    }
    if let Some(entry) = permissions.fetch.iter().find(|e| fetch_rule(e).is_none()) {
        return Err(format!(
            "fetch entry {entry:?} must be an https URL with a path, like https://api.example.com/, or http to this computer on one port, like http://127.0.0.1:4096/, optionally after GET or POST (a POST URL may use * for one segment and end with {{field=value}})"
        ));
    }
    if let Some((name, prefix)) = permissions.secrets.iter().find(|(name, prefix)| !valid_secret_name(name) || !https_prefix_ok(prefix)) {
        return Err(format!(
            "secret {name:?} needs a name of letters, digits, - and _, and the https URL prefix it's sent to, like https://api.example.com/, not {prefix:?}"
        ));
    }
    let flags_ok = |e: &str| {
        let (_, flags) = exec_entry(e);
        e.matches('[').count() <= 1 && flags.is_none_or(|f| e.trim_end().ends_with(']') && f.iter().all(|w| w.starts_with('-')))
    };
    for (name, entries) in [("exec", &permissions.exec), ("processes", &permissions.processes)] {
        if let Some(entry) = entries.iter().find(|e| !flags_ok(e)) {
            return Err(format!(
                "{name} entry {entry:?} may end with one [...] listing the flags it allows, like az boards work-item update [--id --state], or [] for none"
            ));
        }
    }
    if let Some(entry) = permissions.post.iter().find(|e| post_entry(e).is_none()) {
        return Err(format!("post entry {entry:?} must be gh, glab or az and an API path, like gh repos/*/*/issues/*/comments"));
    }
    if let Some(entry) = permissions.write_files.iter().find(|e| !write_file_name_ok(e)) {
        return Err(format!("writeFiles entry {entry:?} must be a file name of letters, digits, . _ and -, like CLAUDE.md, not a path"));
    }
    if let Some(entry) = permissions.panes.iter().flatten().find(|e| e.trim().is_empty() || !e.split_ascii_whitespace().all(plain_word)) {
        return Err(format!("panes entry {entry:?} must be a program and its arguments, using only letters, digits and -_./:=@%+,"));
    }
    Ok(())
}

/// A `writeFiles` entry: a plain file name, up to 64 characters, that doesn't start with a dot.
fn write_file_name_ok(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && !name.starts_with('.') && !name.contains("..") && name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `relative` as it is joined to the plugin folder. On Windows, joining `\\server\share\x` or `C:x` gives that path and not
/// one in the folder, and the server would get the user's login before anything could check where the path leads.
fn inside_only(relative: &str, windows: bool) -> Option<&str> {
    let relative = relative.trim_start_matches('/');
    (!windows || !(relative.starts_with('\\') || relative.contains(':'))).then_some(relative)
}

/// A file inside the plugin folder; `None` if the path escapes it (`..`, symlinks out).
pub fn resolve(dir: &Path, relative: &str) -> Option<PathBuf> {
    let root = dir.canonicalize().ok()?;
    let path = root.join(inside_only(relative, cfg!(windows))?).canonicalize().ok()?;
    path.starts_with(&root).then_some(path)
}

pub fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("html") => "text/html",
        Some("json") => "application/json",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Popover, SettingsPage};

    /// `writeFiles` names files, never paths: a name that could reach another folder or hide as a dotfile stops the plugin loading.
    #[test]
    fn write_files_are_plain_file_names() {
        let dir = std::env::temp_dir().join(format!("wings-write-files-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let load_with = |names: &[&str]| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "permissions": { "writeFiles": names } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let loaded = load_with(&["CLAUDE.md", "CLAUDE.local.md"]).unwrap();
        assert!(crate::permissions::may_write_file(&loaded, "CLAUDE.md") && !crate::permissions::may_write_file(&loaded, "AGENTS.md"));
        for bad in ["", "../CLAUDE.md", "a/CLAUDE.md", "a\\b.md", ".zshrc", "a..md", "with space.md"] {
            let error = load_with(&[bad]).err().unwrap_or_else(|| panic!("{bad:?} loaded"));
            assert!(error.contains("writeFiles entry"), "{bad:?}: {error}");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    /// On Windows each of these replaces the plugin's folder when joined to it, and installing the plugin would ask the
    /// server in it for a file, before you approve anything.
    #[test]
    fn a_page_on_another_drive_or_server_is_refused_before_the_disk_is_asked() {
        for path in [r"\\server\share\page.wasm", r"/\server\share\page.wasm", r"\Windows\x", "C:x.wasm", r"C:\x.wasm", "page.wasm:x"] {
            assert_eq!(inside_only(path, true), None, "{path}");
        }
        for path in ["page.wasm", "/dist/native/page.wasm", "//dist/page.wasm"] {
            assert_eq!(inside_only(path, true), Some(path.trim_start_matches('/')));
            assert_eq!(inside_only(path, false), Some(path.trim_start_matches('/')));
        }
        assert_eq!(inside_only("a:b", false), Some("a:b"), "a name like any other elsewhere");
        #[cfg(windows)]
        {
            let dir = std::env::temp_dir().join(format!("wings-main-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            let load_with = |id: &str, main: &str| {
                let m = serde_json::json!({ "id": id, "name": "T", "version": "1", "api": 1, "main": main });
                fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
                load(&dir).err().unwrap()
            };
            assert_eq!(load_with("t", r"\\wings.invalid\share\main.wasm"), "main is outside the plugin folder");
            assert!(load_with("com1", "main.wasm").contains("invalid id"));
            fs::remove_dir_all(&dir).unwrap();
        }
    }

    #[test]
    fn a_plugin_without_its_built_main_says_so() {
        let dir = std::env::temp_dir().join(format!("wings-unbuilt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("wings-plugin.json"), r#"{ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js" }"#).unwrap();
        assert!(load(&dir).err().unwrap().contains("main.js isn't built"));
        fs::remove_dir_all(dir.join("src")).unwrap();
        assert_eq!(load(&dir).err().unwrap(), "main.js is missing");
        fs::write(dir.join("main.js"), "").unwrap();
        assert!(load(&dir).is_ok());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ui_accepts_status_next_to_badges_and_refuses_unknown_kinds() {
        let dir = std::env::temp_dir().join(format!("wings-ui-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |ui: &str| format!(r#"{{ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {{ "ui": [{ui}] }} }}"#);
        fs::write(dir.join("wings-plugin.json"), manifest(r#""badges", "status""#)).unwrap();
        assert_eq!(load(&dir).unwrap().manifest.contributes.ui, ["badges", "status"]);
        fs::write(dir.join("wings-plugin.json"), manifest(r#""strip""#)).unwrap();
        assert!(load(&dir).err().unwrap().contains("unknown ui \"strip\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn hooks_accept_stop_and_a_retired_event_and_refuse_other_events() {
        assert_eq!(HOOK_EVENTS, ["SessionStart", "PreToolUse", "UserPromptSubmit", "Stop"]);
        let dir = std::env::temp_dir().join(format!("wings-hooks-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest =
            |hooks: &str| format!(r#"{{ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {{ "hooks": [{hooks}] }} }}"#);
        fs::write(dir.join("wings-plugin.json"), manifest(r#""SessionStart", "Stop""#)).unwrap();
        assert_eq!(load(&dir).unwrap().manifest.contributes.hooks, ["SessionStart", "Stop"]);
        // A copy installed before Wings stopped sending `Journal` still loads, so it can be updated.
        fs::write(dir.join("wings-plugin.json"), manifest(r#""SessionStart", "Journal""#)).unwrap();
        assert_eq!(load(&dir).unwrap().manifest.contributes.hooks, ["SessionStart", "Journal"]);
        fs::write(dir.join("wings-plugin.json"), manifest(r#""Notification""#)).unwrap();
        assert!(load(&dir).err().unwrap().contains("unknown hook \"Notification\""));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tool_can_be_cli_only_and_that_alone_is_not_a_different_tool() {
        let dir = std::env::temp_dir().join(format!("wings-cli-only-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |extra: &str| {
            format!(r#"{{ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {{ "mcpTools": [{{ "name": "a", "description": "A"{extra} }}, {{ "name": "b" }}] }} }}"#)
        };
        fs::write(dir.join("wings-plugin.json"), manifest(r#", "cliOnly": true"#)).unwrap();
        let tools = load(&dir).unwrap().manifest.contributes.mcp_tools;
        assert_eq!(tools.iter().map(|t| t.cli_only).collect::<Vec<_>>(), [true, false]);
        // Left out, it is off; not a boolean, it is refused. Flipping it keeps an approval, as it asks for nothing new.
        fs::write(dir.join("wings-plugin.json"), manifest("")).unwrap();
        let plain = load(&dir).unwrap().manifest.contributes.mcp_tools;
        assert!(!plain[0].cli_only);
        assert_eq!(plain, tools);
        fs::write(dir.join("wings-plugin.json"), manifest(r#", "alwaysLoad": true"#)).unwrap();
        let early = load(&dir).unwrap().manifest.contributes.mcp_tools;
        assert_eq!(early.iter().map(|t| t.always_load).collect::<Vec<_>>(), [true, false]);
        assert!(!tools[0].always_load);
        assert_eq!(early, plain);
        fs::write(dir.join("wings-plugin.json"), manifest(r#", "cliOnly": "yes""#)).unwrap();
        assert!(load(&dir).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_instructions_are_capped() {
        let dir = std::env::temp_dir().join(format!("wings-instr-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |text: &str| {
            format!(r#"{{ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {{ "mcpInstructions": "{text}" }} }}"#)
        };
        fs::write(dir.join("wings-plugin.json"), manifest(&"a".repeat(MAX_MCP_INSTRUCTIONS))).unwrap();
        assert_eq!(load(&dir).unwrap().manifest.contributes.mcp_instructions.len(), MAX_MCP_INSTRUCTIONS);
        fs::write(dir.join("wings-plugin.json"), manifest(&"a".repeat(MAX_MCP_INSTRUCTIONS + 1))).unwrap();
        assert!(load(&dir).err().unwrap().contains("mcpInstructions"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn files_cannot_escape_the_plugin_folder() {
        let dir = std::env::temp_dir().join(format!("wings-plugin-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        assert!(resolve(&dir, "/main.js").is_some());
        assert!(resolve(&dir, "../../etc/passwd").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn icons_are_checked_when_the_plugin_loads() {
        let dir = std::env::temp_dir().join(format!("wings-icon-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("img")).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        fs::write(dir.join("sidebar.html"), "").unwrap();
        let svg = r#"<?xml version="1.0"?><!-- lucide --><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0h24"/></svg>"#;
        fs::write(dir.join("icon.svg"), svg).unwrap();
        fs::write(dir.join("img/nested.svg"), "<svg/>").unwrap();
        fs::write(dir.join("big.svg"), format!("<svg>{}</svg>", " ".repeat(ICON_MAX_BYTES as usize))).unwrap();
        fs::write(dir.join("page.svg"), "<html><svg></svg></html>").unwrap();
        fs::write(dir.join("entity.svg"), "<!DOCTYPE svg [<!ENTITY a \"b\">]><svg></svg>").unwrap();
        fs::write(dir.join("binary.svg"), [0xff, 0xfe, 0x00]).unwrap();
        fs::write(dir.join("notsvg.png"), "<svg/>").unwrap();
        let outside = dir.with_file_name(format!("{}-outside.svg", dir.file_name().unwrap().to_string_lossy()));
        fs::write(&outside, "<svg/>").unwrap();
        // Without the link, as on Windows, `link.svg` is a missing file, refused with the same words.
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, dir.join("link.svg")).unwrap();
        let manifest = |icon: Option<&str>, sidebar_icon: Option<&str>| {
            let mut sidebar = serde_json::json!({ "id": "s", "title": "S", "page": "sidebar.html" });
            if let Some(i) = sidebar_icon {
                sidebar["icon"] = i.into();
            }
            let mut m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "sidebars": [sidebar] } });
            if let Some(i) = icon {
                m["icon"] = i.into();
            }
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let ok = manifest(Some("icon.svg"), None).unwrap();
        assert_eq!(ok.icon_svg.as_deref(), Some(svg));
        assert_eq!(ok.manifest.contributes.sidebars[0].icon, "");
        assert_eq!(manifest(Some("img/nested.svg"), Some("clock")).unwrap().icon_svg.as_deref(), Some("<svg/>"));
        assert_eq!(manifest(None, Some("clock")).unwrap().icon_svg, None);
        assert!(manifest(None, Some("not-an-icon")).err().unwrap().contains("sidebar icon"));
        let outside_path = outside.to_string_lossy().to_string();
        for (bad, error) in [
            ("../wings-icon-outside.svg", "must be a relative path"),
            (outside_path.as_str(), "must be a relative path"),
            ("/icon.svg", "must be a relative path"),
            ("img/../icon.svg", "must be a relative path"),
            ("img\\..\\icon.svg", "must be a relative path"),
            ("", "must be a relative path"),
            ("notsvg.png", "must be a relative path"),
            ("link.svg", "isn't a file in the plugin folder"),
            ("missing.svg", "isn't a file in the plugin folder"),
            ("img", "must be a relative path"),
            ("big.svg", "is over 32 KB"),
            ("page.svg", "isn't an SVG"),
            ("entity.svg", "isn't an SVG"),
            ("binary.svg", "isn't UTF-8"),
        ] {
            let e = manifest(Some(bad), None).err().unwrap_or_else(|| panic!("{bad:?} was accepted"));
            assert!(e.contains(error), "{bad:?}: {e}");
        }
        for (text, svg) in [
            ("<svg/>", true),
            ("\u{feff}\n<svg width=\"1\">", true),
            ("<svgx/>", false),
            ("<svg", false),
            ("", false),
            ("<!-- never closed <svg/>", false),
            ("<?xml <svg/>", false),
        ] {
            assert_eq!(is_svg(text), svg, "{text:?}");
        }
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_file(&outside);
    }

    #[test]
    fn sidebar_popovers_are_checked_when_the_plugin_loads() {
        let dir = std::env::temp_dir().join(format!("wings-popover-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "sidebar.html", "popover.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |popover: Option<Value>| {
            let mut sidebar = serde_json::json!({ "id": "s", "title": "S", "icon": "clock", "page": "sidebar.html" });
            if let Some(popover) = popover {
                sidebar["popover"] = popover;
            }
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "sidebars": [sidebar] } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let ok = manifest(Some(serde_json::json!({ "page": "popover.html", "width": 340, "height": 420 }))).unwrap();
        assert_eq!(ok.manifest.contributes.sidebars[0].popover, Some(Popover { page: "popover.html".into(), width: 340, height: 420 }));
        for (width, height) in [(240, 160), (480, 640)] {
            assert!(manifest(Some(serde_json::json!({ "page": "popover.html", "width": width, "height": height }))).is_ok(), "{width}x{height}");
        }
        for (bad, error) in [
            (serde_json::json!({ "page": "popover.html", "width": 239, "height": 420 }), "popover must be"),
            (serde_json::json!({ "page": "popover.html", "width": 481, "height": 420 }), "popover must be"),
            (serde_json::json!({ "page": "popover.html", "width": 340, "height": 159 }), "popover must be"),
            (serde_json::json!({ "page": "popover.html", "width": 340, "height": 641 }), "popover must be"),
            (serde_json::json!({ "page": "../popover.html", "width": 340, "height": 420 }), "isn't in the plugin folder"),
            (serde_json::json!({ "page": "missing.html", "width": 340, "height": 420 }), "isn't in the plugin folder"),
            (serde_json::json!({ "page": "popover.html" }), "missing field"),
        ] {
            assert!(manifest(Some(bad.clone())).err().unwrap().contains(error), "{bad}");
        }
        // A sidebar without one serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(None).unwrap().manifest.contributes.sidebars[0].clone();
        assert_eq!(plain.popover, None);
        assert!(serde_json::to_value(&plain).unwrap().get("popover").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_view_that_resumes_sessions_names_known_agents_and_opens_as_a_tab() {
        let dir = std::env::temp_dir().join(format!("wings-resumes-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "page.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |resumes: Value, opens: Value| {
            let view = serde_json::json!({ "id": "v", "title": "V", "page": "page.html", "opens": opens, "resumes": resumes });
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "views": [view] } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let ok = manifest(serde_json::json!(["claude"]), serde_json::json!(["tab"])).unwrap();
        assert_eq!(ok.manifest.contributes.views[0].resumes, ["claude"]);
        assert!(manifest(serde_json::json!(["claude"]), serde_json::json!(["modal"])).err().unwrap().contains("needs \"tab\" in opens"));
        assert!(manifest(serde_json::json!(["gemini"]), serde_json::json!(["tab"])).err().unwrap().contains("resumes must list"));
        // Without it a view serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(serde_json::json!([]), serde_json::json!(["tab"])).unwrap().manifest.contributes.views[0].clone();
        assert!(serde_json::to_value(&plain).unwrap().get("resumes").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn view_new_tab_and_multiple_need_a_tab_and_stay_out_of_older_manifests() {
        let dir = std::env::temp_dir().join(format!("wings-newtab-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "page.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |extra: Value, opens: Value| {
            let mut view = serde_json::json!({ "id": "v", "title": "V", "page": "page.html", "opens": opens });
            for (k, v) in extra.as_object().unwrap() {
                view[k] = v.clone();
            }
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "views": [view] } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let ok = manifest(serde_json::json!({ "newTab": true, "multiple": true }), serde_json::json!(["modal", "tab"])).unwrap();
        let view = &ok.manifest.contributes.views[0];
        assert!(view.new_tab && view.multiple);
        assert_eq!(serde_json::to_value(view).unwrap()["newTab"], true);
        for extra in [serde_json::json!({ "newTab": true }), serde_json::json!({ "multiple": true }), serde_json::json!({ "noProject": true })] {
            assert!(manifest(extra, serde_json::json!(["modal"])).err().unwrap().contains("need \"tab\" in opens"));
        }
        let free = manifest(serde_json::json!({ "noProject": true }), serde_json::json!(["tab"])).unwrap().manifest.contributes.views[0].clone();
        assert!(free.no_project);
        assert_eq!(serde_json::to_value(&free).unwrap()["noProject"], true);
        // Without them a view serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(serde_json::json!({}), serde_json::json!(["tab"])).unwrap().manifest.contributes.views[0].clone();
        assert!(!plain.new_tab && !plain.multiple && !plain.no_project);
        let json = serde_json::to_value(&plain).unwrap();
        assert!(json.get("newTab").is_none() && json.get("multiple").is_none() && json.get("noProject").is_none() && json.get("button").is_none());
        assert!(plain.button);
        // `button: false` keeps a one-item page out of the title bar, and is kept when saved.
        let item =
            manifest(serde_json::json!({ "multiple": true, "button": false }), serde_json::json!(["tab"])).unwrap().manifest.contributes.views[0].clone();
        assert!(!item.button);
        assert_eq!(serde_json::to_value(&item).unwrap()["button"], false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn project_sections_are_checked_and_stay_out_of_older_manifests() {
        let dir = std::env::temp_dir().join(format!("wings-sections-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |sections: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "projectSections": sections } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let icon = PANEL_ICONS[0].clone();
        let ok = manifest(serde_json::json!([{ "id": "prs", "title": "Pull requests", "icon": icon }, { "id": "notes", "title": "Notes" }])).unwrap();
        let sections = &ok.manifest.contributes.project_sections;
        let sorted = manifest(serde_json::json!([{ "id": "a", "title": "S", "sorts": [{ "id": "status", "label": "Status" }] }])).unwrap();
        assert_eq!(serde_json::to_value(&sorted.manifest.contributes).unwrap()["projectSections"][0]["sorts"][0]["label"], "Status");
        assert!(serde_json::to_value(&ok.manifest.contributes).unwrap()["projectSections"][0].get("sorts").is_none());
        assert_eq!((sections[0].id.as_str(), sections[1].icon.as_str()), ("prs", ""));
        assert_eq!(serde_json::to_value(&ok.manifest.contributes).unwrap()["projectSections"][0]["title"], "Pull requests");
        // A section without `all` serializes as before, so its approval stays.
        assert!(serde_json::to_value(&ok.manifest.contributes).unwrap()["projectSections"][0].get("all").is_none());
        let many: Vec<Value> = (0..9).map(|i| serde_json::json!({ "id": format!("s{i}"), "title": "S" })).collect();
        for (bad, error) in [
            (serde_json::json!(many), "at most 8"),
            (serde_json::json!([{ "id": "Bad Id", "title": "S" }]), "needs an id"),
            (serde_json::json!([{ "id": "", "title": "S" }]), "needs an id"),
            (serde_json::json!([{ "id": "a", "title": "" }]), "needs an id"),
            (serde_json::json!([{ "id": "a", "title": "x".repeat(41) }]), "needs an id"),
            (serde_json::json!([{ "id": "a", "title": "S" }, { "id": "a", "title": "T" }]), "used twice"),
            (serde_json::json!([{ "id": "a", "title": "S", "icon": "nope" }]), "icon"),
            // `all` must be a view that opens as a tab; this manifest has no views at all.
            (serde_json::json!([{ "id": "a", "title": "S", "all": "list" }]), "all view"),
            (serde_json::json!([{ "id": "a", "title": "S", "sorts": [{ "id": "x", "label": "X" }, { "id": "x", "label": "Y" }] }]), "sorts"),
            (serde_json::json!([{ "id": "a", "title": "S", "sorts": [{ "id": "x", "label": "" }] }]), "sorts"),
        ] {
            assert!(manifest(bad.clone()).err().unwrap().contains(error), "{bad}");
        }
        // Without them the contributes serialize as before, so plugins approved earlier keep their grant.
        let plain = manifest(serde_json::json!([])).unwrap();
        assert!(serde_json::to_value(&plain.manifest.contributes).unwrap().get("projectSections").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn blocks_are_checked_and_stay_out_of_older_manifests() {
        let dir = std::env::temp_dir().join(format!("wings-blocks-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "board.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |blocks: Value| {
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "blocks": blocks } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let icon = PANEL_ICONS[0].clone();
        let ok = manifest(serde_json::json!([{ "id": "board", "title": "Board", "page": "board.html", "icon": icon, "minHeight": 200 }, { "id": "other", "title": "Other", "page": "board.html" }])).unwrap();
        let blocks = &ok.manifest.contributes.blocks;
        assert_eq!((blocks[0].min_height, blocks[1].min_height, blocks[1].icon.as_str()), (Some(200), None, ""));
        let json = serde_json::to_value(&ok.manifest.contributes).unwrap();
        assert_eq!(json["blocks"][0]["minHeight"], 200);
        assert!(json["blocks"][1].get("minHeight").is_none());
        let block = |extra: Value| {
            let mut b = serde_json::json!({ "id": "a", "title": "A", "page": "board.html" });
            b.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            b
        };
        let many: Vec<Value> = (0..9).map(|i| serde_json::json!({ "id": format!("b{i}"), "title": "B", "page": "board.html" })).collect();
        assert!(manifest(serde_json::json!(many[..8])).is_ok());
        for (bad, error) in [
            (serde_json::json!(many), "at most 8"),
            (serde_json::json!([block(serde_json::json!({ "id": "Bad Id" }))]), "needs an id"),
            (serde_json::json!([block(serde_json::json!({ "title": "" }))]), "needs an id"),
            (serde_json::json!([block(serde_json::json!({ "title": "x".repeat(41) }))]), "needs an id"),
            (serde_json::json!([block(serde_json::json!({})), block(serde_json::json!({}))]), "used twice"),
            (serde_json::json!([block(serde_json::json!({ "icon": "nope" }))]), "icon"),
            (serde_json::json!([block(serde_json::json!({ "minHeight": 79 }))]), "minHeight"),
            (serde_json::json!([block(serde_json::json!({ "minHeight": 801 }))]), "minHeight"),
            (serde_json::json!([block(serde_json::json!({ "page": "missing.html" }))]), "isn't in the plugin folder"),
            (serde_json::json!([block(serde_json::json!({ "page": "../x.html" }))]), "isn't in the plugin folder"),
        ] {
            assert!(manifest(bad.clone()).err().unwrap().contains(error), "{bad}");
        }
        for h in [80, 800] {
            assert!(manifest(serde_json::json!([block(serde_json::json!({ "minHeight": h }))])).is_ok());
        }
        let plain = manifest(serde_json::json!([])).unwrap();
        assert!(serde_json::to_value(&plain.manifest.contributes).unwrap().get("blocks").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_are_checked_and_stay_out_of_older_manifests() {
        let dir = std::env::temp_dir().join(format!("wings-links-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "issue.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |links: Value| {
            let views = serde_json::json!([{ "id": "issue", "title": "Issue", "page": "issue.html", "opens": ["tab"] }, { "id": "side", "title": "Side", "page": "issue.html" }]);
            let m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": { "views": views, "links": links } });
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let issue = serde_json::json!({ "id": "issue", "title": "Issue", "pattern": "[A-Z]{1,3}-[0-9]{1,9}", "view": "issue", "arg": "key" });
        let local = serde_json::json!({ "id": "local", "title": "Dev server", "pattern": "http://localhost:[0-9]{2,5}", "url": true });
        let ok = manifest(serde_json::json!([issue, local])).unwrap();
        let links = &ok.manifest.contributes.links;
        assert_eq!((links[0].arg.as_str(), links[1].url, links[1].view.as_str()), ("key", true, ""));
        let with = |change: Value| {
            let mut link = issue.clone();
            link.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            serde_json::json!([link])
        };
        for (bad, error) in [
            (with(serde_json::json!({ "view": "side" })), "open as a tab"),
            (with(serde_json::json!({ "view": "missing" })), "open as a tab"),
            (with(serde_json::json!({ "arg": "" })), "open as a tab"),
            (with(serde_json::json!({ "arg": "a.b" })), "open as a tab"),
            (with(serde_json::json!({ "url": true })), "open as a tab"),
            (with(serde_json::json!({ "pattern": "x*" })), "matches empty text"),
            (with(serde_json::json!({ "pattern": "(" })), "isn't a regular expression"),
            (with(serde_json::json!({ "id": "Bad Id" })), "needs an id"),
            (serde_json::json!([issue, issue]), "used twice"),
            (serde_json::json!((0..9).map(|i| { let mut l = issue.clone(); l["id"] = format!("l{i}").into(); l }).collect::<Vec<_>>()), "at most 8"),
        ] {
            assert!(manifest(bad.clone()).err().unwrap().contains(error), "{bad}");
        }
        // Without them `contributes` serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(serde_json::json!([])).unwrap();
        assert!(serde_json::to_value(&plain.manifest.contributes).unwrap().get("links").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_providers_are_checked_and_stay_out_of_older_manifests() {
        let dir = std::env::temp_dir().join(format!("wings-providers-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.js"), "").unwrap();
        let manifest = |providers: Option<Value>| {
            let mut m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {} });
            if let Some(providers) = providers {
                m["contributes"]["sessionProviders"] = providers;
            }
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let claude = serde_json::json!({ "id": "claude", "name": "Claude Code", "icon": "message" });
        let ok = manifest(Some(serde_json::json!([claude, { "id": "open-code", "name": "OpenCode" }]))).unwrap();
        let providers = &ok.manifest.contributes.session_providers;
        assert_eq!((providers[0].id.as_str(), providers[0].name.as_str()), ("claude", "Claude Code"));
        assert_eq!(providers[1].icon, "");
        assert!(serde_json::to_value(&ok.manifest.contributes).unwrap()["sessionProviders"][1].get("icon").is_none());
        let with = |change: Value| {
            let mut provider = claude.clone();
            provider.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
            serde_json::json!([provider])
        };
        let nine: Vec<Value> = (0..9).map(|i| serde_json::json!({ "id": format!("p{i}"), "name": "P" })).collect();
        for (bad, error) in [
            (with(serde_json::json!({ "id": "Bad Id" })), "needs an id"),
            (with(serde_json::json!({ "id": "a/b" })), "needs an id"),
            (with(serde_json::json!({ "id": "" })), "needs an id"),
            (with(serde_json::json!({ "name": "" })), "needs an id"),
            (with(serde_json::json!({ "name": "x".repeat(41) })), "needs an id"),
            (with(serde_json::json!({ "icon": "nope" })), "icon"),
            (serde_json::json!([claude, claude]), "used twice"),
            (serde_json::json!(nine), "at most 8"),
            (serde_json::json!([{ "name": "No id" }]), "missing field"),
            (serde_json::json!({ "id": "claude", "name": "Claude Code" }), "invalid type"),
        ] {
            assert!(manifest(Some(bad.clone())).err().unwrap().contains(error), "{bad}");
        }
        // Without any, `contributes` serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(None).unwrap().manifest.contributes;
        assert!(plain.session_providers.is_empty());
        assert!(serde_json::to_value(&plain).unwrap().get("sessionProviders").is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_page_is_checked_when_the_plugin_loads() {
        let dir = std::env::temp_dir().join(format!("wings-settings-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for file in ["main.js", "settings.html"] {
            fs::write(dir.join(file), "").unwrap();
        }
        let manifest = |settings: Option<Value>| {
            let mut m = serde_json::json!({ "id": "t", "name": "T", "version": "1", "api": 1, "main": "main.js", "contributes": {} });
            if let Some(settings) = settings {
                m["contributes"]["settings"] = settings;
            }
            fs::write(dir.join("wings-plugin.json"), m.to_string()).unwrap();
            load(&dir)
        };
        let ok = manifest(Some(serde_json::json!({ "page": "settings.html" }))).unwrap();
        assert_eq!(ok.manifest.contributes.settings, Some(SettingsPage { page: "settings.html".into(), pages: Vec::new() }));
        // Without `pages` it serializes as before, so an approved plugin keeps its grant.
        assert!(serde_json::to_value(&ok.manifest.contributes).unwrap()["settings"].get("pages").is_none());
        let paged = manifest(Some(serde_json::json!({
            "page": "settings.html",
            "pages": [{ "id": "chats", "title": "Chats" }, { "id": "usage", "title": "Usage limits", "icon": "gauge" }]
        })))
        .unwrap();
        let pages = paged.manifest.contributes.settings.unwrap().pages;
        assert_eq!(pages.len(), 2);
        assert_eq!((pages[0].id.as_str(), pages[0].icon.as_str()), ("chats", ""));
        assert_eq!(pages[1].icon, "gauge");
        let nine: Vec<_> = (0..9).map(|i| serde_json::json!({ "id": format!("p{i}"), "title": "P" })).collect();
        for (bad, error) in [
            (serde_json::json!({ "page": "settings.html", "pages": [{ "id": "a", "title": "A" }, { "id": "a", "title": "B" }] }), "used twice"),
            (serde_json::json!({ "page": "settings.html", "pages": [{ "id": "A b", "title": "A" }] }), "needs an id"),
            (serde_json::json!({ "page": "settings.html", "pages": [{ "id": "a", "title": "" }] }), "needs an id"),
            (serde_json::json!({ "page": "settings.html", "pages": [{ "id": "a", "title": "A", "icon": "nope" }] }), "icon"),
            (serde_json::json!({ "page": "settings.html", "pages": nine }), "at most 8"),
        ] {
            assert!(manifest(Some(bad.clone())).err().unwrap().contains(error), "{bad}");
        }
        for (bad, error) in [
            (serde_json::json!({ "page": "../settings.html" }), "isn't in the plugin folder"),
            (serde_json::json!({ "page": "missing.html" }), "isn't in the plugin folder"),
            (serde_json::json!({}), "missing field"),
            (serde_json::json!([{ "page": "settings.html" }]), "invalid type"),
        ] {
            assert!(manifest(Some(bad.clone())).err().unwrap().contains(error), "{bad}");
        }
        // Without one, `contributes` serializes as before, so plugins approved earlier keep their grant.
        let plain = manifest(None).unwrap().manifest.contributes;
        assert_eq!(plain.settings, None);
        assert!(serde_json::to_value(&plain).unwrap().get("settings").is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod repo_plugins_tests {
    /// Every plugin in the repo's `plugins/` passes the checks an install runs: a manifest this app refuses can't be
    /// installed from the store either.
    #[test]
    fn every_plugin_in_the_repo_loads() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins");
        let mut checked = 0;
        for entry in std::fs::read_dir(&root).unwrap().flatten() {
            if entry.path().join("wings-plugin.json").is_file() {
                // Past the Wings version, which the crate's own 0.1.0 would refuse.
                let text = std::fs::read_to_string(entry.path().join("wings-plugin.json")).unwrap();
                let manifest: super::Manifest = serde_json::from_str(&text).unwrap();
                super::checked(&entry.path(), manifest).unwrap_or_else(|why| panic!("{}: {why}", entry.path().display()));
                checked += 1;
            }
        }
        assert!(checked > 5, "found {checked} plugins in {}", root.display());
    }
}
